use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read as _, Write as _},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::generator::{FuzzMode, TestCase};

// ---------------------------------------------------------------------------
// RunResult
// ---------------------------------------------------------------------------

/// Captured output from one binary invocation.
#[derive(Debug, Clone)]
pub struct RunResult {
    /// Exit code of the process, or `None` if it was killed by the timeout.
    pub exit_code: Option<i32>,
    /// Spool-directory contents after the run: `filename → bytes`.
    pub spool_after: BTreeMap<String, Vec<u8>>,
    /// Content of the captured stdout.
    pub stdout: Vec<u8>,
    /// Whether the process was killed due to timeout.
    pub timed_out: bool,
}

// ---------------------------------------------------------------------------
// Discrepancy types
// ---------------------------------------------------------------------------

/// A single difference found between the two binary outputs.
#[derive(Debug, Clone)]
pub enum Discrepancy {
    /// The two binaries disagree on success vs failure.
    ExitCodeMismatch { original: Option<i32>, rust: Option<i32> },
    /// The spool file exists in both runs but has different content.
    SpoolFileContentMismatch { name: String, original: Vec<u8>, rust: Vec<u8> },
    /// The spool file is present in one run but absent in the other.
    SpoolFileMissing { name: String, present_in_original: bool },
    /// One binary timed out but the other did not.
    TimeoutMismatch { original_timed_out: bool, rust_timed_out: bool },
}

// ---------------------------------------------------------------------------
// Test-case execution
// ---------------------------------------------------------------------------

/// Configuration for a single differential run.
pub struct RunConfig<'paths> {
    /// Path to the original `anacron` binary.
    pub original_bin: &'paths str,
    /// Path to the `anacron-rs` binary.
    pub rust_bin: &'paths str,
    /// Per-process wall-clock timeout.
    pub timeout: Duration,
    /// Base temporary directory (caller is responsible for creation and cleanup).
    pub tmp_dir: &'paths Path,
}

/// Executes both binaries for the given test case and returns their results.
pub fn run_test_case(config: &RunConfig<'_>, case: &TestCase) -> io::Result<(RunResult, RunResult)> {
    let tab_path = config.tmp_dir.join("anacrontab");
    let orig_spool = config.tmp_dir.join("spool-orig");
    let rust_spool = config.tmp_dir.join("spool-rust");

    // Write anacrontab.
    write_file(&tab_path, case.tab_content.as_bytes())?;

    // Create and populate spool directories.
    fs::create_dir_all(&orig_spool)?;
    fs::create_dir_all(&rust_spool)?;
    populate_spool(&orig_spool, &case.pre_spool)?;
    populate_spool(&rust_spool, &case.pre_spool)?;

    // Build the real argument lists from the template args.
    let orig_args = resolve_args(&case.args, &tab_path, &orig_spool);
    let rust_args = resolve_args(&case.args, &tab_path, &rust_spool);

    // Run both binaries.
    let orig_result = run_binary(config.original_bin, &orig_args, &orig_spool, config.timeout)?;
    let rust_result = run_binary(config.rust_bin, &rust_args, &rust_spool, config.timeout)?;

    Ok((orig_result, rust_result))
}

/// Compares the two run results and returns a list of discrepancies.
pub fn compare(original: &RunResult, rust: &RunResult, mode: &FuzzMode) -> Vec<Discrepancy> {
    let mut discrepancies = Vec::new();

    // Timeout mismatch.
    if original.timed_out != rust.timed_out {
        discrepancies.push(Discrepancy::TimeoutMismatch {
            original_timed_out: original.timed_out,
            rust_timed_out: rust.timed_out,
        });
    }

    // Exit-code comparison: both must agree on success (0) vs failure (non-0).
    let orig_success = original.exit_code == Some(0);
    let rust_success = rust.exit_code == Some(0);
    if orig_success != rust_success {
        discrepancies.push(Discrepancy::ExitCodeMismatch {
            original: original.exit_code,
            rust: rust.exit_code,
        });
    }

    // Spool-file comparison for modes that write spool files.
    if matches!(mode, FuzzMode::UpdateOnly | FuzzMode::RunJobs) {
        compare_spool(&original.spool_after, &rust.spool_after, &mut discrepancies);
    }

    discrepancies
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Replaces the placeholder strings `TABFILE` and `SPOOLDIR` with the real paths.
fn resolve_args(template: &[String], tab: &Path, spool: &Path) -> Vec<String> {
    template
        .iter()
        .map(|arg| {
            if arg == "TABFILE" {
                tab.to_string_lossy().into_owned()
            } else if arg == "SPOOLDIR" {
                spool.to_string_lossy().into_owned()
            } else {
                arg.clone()
            }
        })
        .collect()
}

/// Writes `data` to `path`, creating or truncating the file.
fn write_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(data)
}

/// Populates a spool directory from a list of `(filename, content)` pairs.
fn populate_spool(spool_dir: &Path, files: &[(String, Vec<u8>)]) -> io::Result<()> {
    for (name, content) in files {
        // Sanitise: strip any leading '/' or '..' components to prevent path traversal.
        let safe_name = name
            .trim_start_matches('/')
            .trim_start_matches("..")
            .replace('/', "_");
        if safe_name.is_empty() {
            continue;
        }
        write_file(&spool_dir.join(&safe_name), content)?;
    }
    Ok(())
}

/// Reads all files in `dir` into a `BTreeMap<filename, bytes>`.
fn collect_spool(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut map = BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else { return map };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else { continue };
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Ok(bytes) = fs::read(entry.path()) {
            let _ = map.insert(name, bytes);
        }
    }
    map
}

/// Runs a single binary with the given arguments and captures its output.
fn run_binary(binary: &str, args: &[String], spool_dir: &Path, timeout: Duration) -> io::Result<RunResult> {
    let mut child = Command::new(binary)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    let (stdout, timed_out, exit_code) = wait_with_timeout(&mut child, timeout)?;
    let spool_after = collect_spool(spool_dir);

    Ok(RunResult { exit_code, spool_after, stdout, timed_out })
}

/// Waits for a child process with a timeout, killing it if the deadline is exceeded.
///
/// Returns `(stdout_bytes, timed_out, exit_code)`.
fn wait_with_timeout(child: &mut Child, timeout: Duration) -> io::Result<(Vec<u8>, bool, Option<i32>)> {
    let start = Instant::now();
    let poll_interval = Duration::from_millis(50);

    loop {
        if let Some(status) = child.try_wait()? {
            // Process finished — collect stdout.
            let stdout = child
                .stdout
                .take()
                .map(|mut out| {
                    let mut buf = Vec::new();
                    let _bytes = out.read_to_end(&mut buf).unwrap_or(0);
                    buf
                })
                .unwrap_or_default();
            return Ok((stdout, false, status.code()));
        }
        if start.elapsed() >= timeout {
            let _kill = child.kill();
            let _wait = child.wait();
            return Ok((Vec::new(), true, None));
        }
        thread::sleep(poll_interval);
    }
}

/// Compares two spool-directory maps and appends any differences to `discrepancies`.
fn compare_spool(
    original: &BTreeMap<String, Vec<u8>>,
    rust: &BTreeMap<String, Vec<u8>>,
    discrepancies: &mut Vec<Discrepancy>,
) {
    // Files in original but not in rust.
    for name in original.keys() {
        if !rust.contains_key(name) {
            discrepancies.push(Discrepancy::SpoolFileMissing {
                name: name.clone(),
                present_in_original: true,
            });
        }
    }
    // Files in rust but not in original.
    for name in rust.keys() {
        if !original.contains_key(name) {
            discrepancies.push(Discrepancy::SpoolFileMissing {
                name: name.clone(),
                present_in_original: false,
            });
        }
    }
    // Files present in both: compare date content (first 8 bytes).
    for (name, orig_bytes) in original {
        if let Some(rust_bytes) = rust.get(name) {
            let orig_date = orig_bytes.get(..8).unwrap_or(orig_bytes.as_slice());
            let rust_date = rust_bytes.get(..8).unwrap_or(rust_bytes.as_slice());
            if orig_date != rust_date {
                discrepancies.push(Discrepancy::SpoolFileContentMismatch {
                    name: name.clone(),
                    original: orig_bytes.clone(),
                    rust: rust_bytes.clone(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{Discrepancy, FuzzMode, RunResult, compare, compare_spool, resolve_args};

    fn make_result(exit_code: Option<i32>, spool: BTreeMap<String, Vec<u8>>) -> RunResult {
        RunResult { exit_code, spool_after: spool, stdout: Vec::new(), timed_out: false }
    }

    #[test]
    fn test_compare_exit_code_mismatch() {
        let orig = make_result(Some(0), BTreeMap::new());
        let rust = make_result(Some(1), BTreeMap::new());
        let discrepancies = compare(&orig, &rust, &FuzzMode::ParseOnly);
        assert!(discrepancies
            .iter()
            .any(|discrepancy| matches!(discrepancy, Discrepancy::ExitCodeMismatch { .. })));
    }

    #[test]
    fn test_compare_exit_code_match() {
        let orig = make_result(Some(0), BTreeMap::new());
        let rust = make_result(Some(0), BTreeMap::new());
        let discrepancies = compare(&orig, &rust, &FuzzMode::ParseOnly);
        assert!(discrepancies.is_empty());
    }

    #[test]
    fn test_compare_spool_content_mismatch() {
        let mut orig_spool = BTreeMap::new();
        let mut rust_spool = BTreeMap::new();
        let _ = orig_spool.insert(String::from("cron.daily"), b"20260515".to_vec());
        let _ = rust_spool.insert(String::from("cron.daily"), b"20260516".to_vec());

        let mut discrepancies = Vec::new();
        compare_spool(&orig_spool, &rust_spool, &mut discrepancies);
        assert!(discrepancies
            .iter()
            .any(|discrepancy| matches!(discrepancy, Discrepancy::SpoolFileContentMismatch { .. })));
    }

    #[test]
    fn test_compare_spool_missing_file() {
        let mut orig_spool = BTreeMap::new();
        let rust_spool = BTreeMap::new();
        let _ = orig_spool.insert(String::from("cron.daily"), b"20260515".to_vec());

        let mut discrepancies = Vec::new();
        compare_spool(&orig_spool, &rust_spool, &mut discrepancies);
        assert!(discrepancies
            .iter()
            .any(|discrepancy| matches!(discrepancy, Discrepancy::SpoolFileMissing { .. })));
    }

    #[test]
    fn test_resolve_args() {
        let template = vec![
            String::from("-t"),
            String::from("TABFILE"),
            String::from("-S"),
            String::from("SPOOLDIR"),
        ];
        let tab = std::path::Path::new("/tmp/tab");
        let spool = std::path::Path::new("/tmp/spool");
        let resolved = resolve_args(&template, tab, spool);
        assert_eq!(resolved, vec!["-t", "/tmp/tab", "-S", "/tmp/spool"]);
    }
}
