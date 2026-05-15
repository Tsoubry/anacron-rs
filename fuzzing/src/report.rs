use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write as _},
    path::Path,
};

use crate::{
    generator::TestCase,
    runner::{Discrepancy, RunResult},
};

// ---------------------------------------------------------------------------
// Failure report
// ---------------------------------------------------------------------------

/// Persists a failed test case (one with discrepancies) to `output_dir/case-N/`.
///
/// The directory structure is:
/// ```text
/// case-N/
///   anacrontab             — the fuzz-generated tab file
///   args.txt               — the CLI arguments used
///   pre-spool/<name>       — spool files before the run
///   orig-stdout.txt        — original anacron stdout
///   orig-exit-code.txt     — original anacron exit code
///   rust-stdout.txt        — anacron-rs stdout
///   rust-exit-code.txt     — anacron-rs exit code
///   orig-post-spool/<name> — spool files after original run
///   rust-post-spool/<name> — spool files after anacron-rs run
///   discrepancies.txt      — human-readable summary
/// ```
pub fn save_case(
    output_dir: &Path,
    case_index: u64,
    case: &TestCase,
    original: &RunResult,
    rust: &RunResult,
    discrepancies: &[Discrepancy],
) -> io::Result<()> {
    let case_dir = output_dir.join(format!("case-{case_index}"));
    fs::create_dir_all(&case_dir)?;

    // Anacrontab content.
    write_bytes(&case_dir.join("anacrontab"), case.tab_content.as_bytes())?;

    // CLI arguments.
    write_bytes(&case_dir.join("args.txt"), case.args.join(" ").as_bytes())?;

    // Pre-existing spool state.
    let pre_spool_dir = case_dir.join("pre-spool");
    fs::create_dir_all(&pre_spool_dir)?;
    for (name, bytes) in &case.pre_spool {
        let safe = safe_filename(name);
        if !safe.is_empty() {
            write_bytes(&pre_spool_dir.join(&safe), bytes)?;
        }
    }

    // Original anacron output.
    write_bytes(&case_dir.join("orig-stdout.txt"), &original.stdout)?;
    write_bytes(
        &case_dir.join("orig-exit-code.txt"),
        format_exit_code(original.exit_code, original.timed_out).as_bytes(),
    )?;

    // Anacron-rs output.
    write_bytes(&case_dir.join("rust-stdout.txt"), &rust.stdout)?;
    write_bytes(
        &case_dir.join("rust-exit-code.txt"),
        format_exit_code(rust.exit_code, rust.timed_out).as_bytes(),
    )?;

    // Post-run spool state.
    save_spool_map(&case_dir.join("orig-post-spool"), &original.spool_after)?;
    save_spool_map(&case_dir.join("rust-post-spool"), &rust.spool_after)?;

    // Discrepancy summary.
    write_bytes(
        &case_dir.join("discrepancies.txt"),
        format_discrepancies(discrepancies).as_bytes(),
    )?;

    Ok(())
}

/// Formats a human-readable summary of all discrepancies.
pub fn format_discrepancies(discrepancies: &[Discrepancy]) -> String {
    let mut out = String::new();
    for discrepancy in discrepancies {
        let line = match discrepancy {
            Discrepancy::ExitCodeMismatch { original, rust } => {
                format!(
                    "EXIT CODE MISMATCH: original={} rust={}\n",
                    format_exit_code(*original, false),
                    format_exit_code(*rust, false),
                )
            }
            Discrepancy::SpoolFileContentMismatch { name, original, rust } => {
                format!(
                    "SPOOL FILE CONTENT MISMATCH: '{name}'\n  original: {}\n  rust:     {}\n",
                    bytes_preview(original),
                    bytes_preview(rust),
                )
            }
            Discrepancy::SpoolFileMissing { name, present_in_original } => {
                let who = if *present_in_original { "original" } else { "rust" };
                format!("SPOOL FILE MISSING: '{name}' present only in {who}\n")
            }
            Discrepancy::TimeoutMismatch { original_timed_out, rust_timed_out } => {
                format!(
                    "TIMEOUT MISMATCH: original_timed_out={original_timed_out} rust_timed_out={rust_timed_out}\n"
                )
            }
        };
        out.push_str(&line);
    }
    out
}

/// Prints a progress line to stdout.
pub fn print_progress(iteration: u64, total: u64, found: u64) {
    let pct = iteration
        .saturating_mul(100)
        .checked_div(total)
        .unwrap_or(0);
    println!("[{iteration:>7}/{total}] {pct}% complete — {found} discrepancies found so far");
}

/// Prints the final summary to stdout.
pub fn print_summary(total: u64, found: u64, output_dir: &Path) {
    println!("\n=== Fuzzing complete ===");
    println!("  Iterations:    {total}");
    println!("  Discrepancies: {found}");
    if found > 0_u64 {
        println!("  Cases saved to: {}", output_dir.display());
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Returns a short printable preview of a byte slice.
fn bytes_preview(bytes: &[u8]) -> String {
    let preview = bytes.get(..bytes.len().min(32)).unwrap_or(bytes);
    let lossy = String::from_utf8_lossy(preview);
    format!("{lossy:?} ({} bytes total)", bytes.len())
}

/// Formats an exit code as a human-readable string.
fn format_exit_code(code: Option<i32>, timed_out: bool) -> String {
    if timed_out {
        return String::from("TIMEOUT");
    }
    match code {
        Some(val) => val.to_string(),
        None => String::from("SIGNAL"),
    }
}

/// Saves a spool-file map to a directory.
fn save_spool_map(dir: &Path, spool: &BTreeMap<String, Vec<u8>>) -> io::Result<()> {
    if spool.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    for (name, bytes) in spool {
        let safe = safe_filename(name);
        if !safe.is_empty() {
            write_bytes(&dir.join(&safe), bytes)?;
        }
    }
    Ok(())
}

/// Strips characters that could cause path traversal or be invalid in filenames.
fn safe_filename(name: &str) -> String {
    name.chars()
        .filter(|ch| ch.is_alphanumeric() || *ch == '.' || *ch == '-' || *ch == '_')
        .collect()
}

/// Writes raw bytes to `path`, creating or truncating the file.
fn write_bytes(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(data)
}

#[cfg(test)]
mod tests {
    use super::{bytes_preview, format_discrepancies, safe_filename};
    use crate::runner::Discrepancy;

    #[test]
    fn test_safe_filename_strips_slashes() {
        assert_eq!(safe_filename("../../etc/passwd"), "....etcpasswd");
        assert_eq!(safe_filename("normal-name"), "normal-name");
        assert_eq!(safe_filename("job_1.daily"), "job_1.daily");
    }

    #[test]
    fn test_format_discrepancies_exit_code() {
        let discrepancies = vec![Discrepancy::ExitCodeMismatch { original: Some(0), rust: Some(1) }];
        let output = format_discrepancies(&discrepancies);
        assert!(output.contains("EXIT CODE MISMATCH"));
    }

    #[test]
    fn test_bytes_preview_short() {
        let preview = bytes_preview(b"20260515");
        assert!(preview.contains("8 bytes"));
    }

    #[test]
    fn test_bytes_preview_long_truncated() {
        let long_bytes: Vec<u8> = (0_u8..100_u8).collect();
        let preview = bytes_preview(&long_bytes);
        assert!(preview.contains("100 bytes total"));
    }
}
