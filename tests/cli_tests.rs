//! Integration tests for the anacron-rs CLI binary.
//!
//! These tests compile the binary and invoke it as a subprocess to verify
//! correct exit codes and output for various flag combinations.

// Integration test binaries share the workspace dependencies but don't use them all.
#![allow(
    unused_crate_dependencies,
    reason = "Integration test crate does not use all library dependencies."
)]
// `.expect()` is the correct idiom for test-setup failures that must abort the test.
#![allow(clippy::expect_used, reason = "Test setup failures must abort the test immediately.")]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// RAII guard that creates a temporary spool directory and removes it on drop.
struct TempSpool(PathBuf);

impl AsRef<Path> for TempSpool {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempSpool {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

impl TempSpool {
    fn new(unique_name: &str) -> Self {
        let path = PathBuf::from(format!("/tmp/anacron-rs-integ-{unique_name}"));
        drop(fs::remove_dir_all(&path));
        fs::create_dir_all(&path).expect("Failed to create temp spool directory");
        Self(path)
    }
}

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_anacron-rs"))
}

fn tab_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(name)
}

// ── Flag tests ────────────────────────────────────────────────────────────────

#[test]
fn cli_capital_s_without_argument_fails() {
    let output = binary().arg("-S").output().expect("Failed to execute binary");
    assert!(!output.status.success());
}

#[test]
fn cli_help_flag_exits_successfully() {
    let output = binary().arg("-h").output().expect("Failed to execute binary");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Usage:"));
}

#[test]
fn cli_long_option_not_supported() {
    let output = binary().arg("--verbose").output().expect("Failed to execute binary");
    assert!(!output.status.success());
}

#[test]
fn cli_multiple_flags_with_help_exits_successfully() {
    // -h causes quick exit regardless of other flags
    let output = binary()
        .arg("-s")
        .arg("-f")
        .arg("-h")
        .output()
        .expect("Failed to execute binary");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Usage:"));
}

#[test]
fn cli_t_without_argument_fails() {
    let output = binary().arg("-t").output().expect("Failed to execute binary");
    assert!(!output.status.success());
}

#[test]
fn cli_unknown_short_flag_fails() {
    let output = binary().arg("-z").output().expect("Failed to execute binary");
    assert!(!output.status.success());
}

#[test]
fn cli_version_flag_exits_successfully() {
    let output = binary().arg("-V").output().expect("Failed to execute binary");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Anacron-rs") || stdout.contains("anacron-rs"));
}

// ── -T (test mode) tests ──────────────────────────────────────────────────────

#[test]
fn cli_test_mode_failingtab_succeeds() {
    let spool = TempSpool::new("failingtab");

    let output = binary()
        .arg("-T")
        .arg("-t")
        .arg(tab_path("failingtab"))
        .arg("-S")
        .arg(spool.as_ref())
        .output()
        .expect("Failed to execute binary");

    assert!(
        output.status.success(),
        "failingtab has valid syntax and should pass -T"
    );
}

#[test]
fn cli_test_mode_invalid_env_vars_fail() {
    let spool = TempSpool::new("testtab");

    let output = binary()
        .arg("-T")
        .arg("-t")
        .arg(tab_path("testtab"))
        .arg("-S")
        .arg(spool.as_ref())
        .output()
        .expect("Failed to execute binary");

    // testtab contains RANDOM_DELAY=NA and PREFERRED_HOUR=NA which are invalid values
    assert!(
        !output.status.success(),
        "testtab with invalid env var values should fail -T"
    );
}

#[test]
fn cli_test_mode_invalid_period_fails() {
    let spool = TempSpool::new("wrongtab");

    let output = binary()
        .arg("-T")
        .arg("-t")
        .arg(tab_path("wrongtab"))
        .arg("-S")
        .arg(spool.as_ref())
        .output()
        .expect("Failed to execute binary");

    assert!(
        !output.status.success(),
        "wrongtab with invalid period keyword should fail -T"
    );
}

#[test]
fn cli_test_mode_nonexistent_tabfile_fails() {
    let spool = TempSpool::new("missing-tab");

    let output = binary()
        .arg("-T")
        .arg("-t")
        .arg("/nonexistent/path/to/anacrontab")
        .arg("-S")
        .arg(spool.as_ref())
        .output()
        .expect("Failed to execute binary");

    assert!(!output.status.success(), "A missing tab file should cause -T to fail");
}

#[test]
fn cli_test_mode_valid_tabfile_succeeds() {
    let spool = TempSpool::new("anacrontab2");

    let output = binary()
        .arg("-T")
        .arg("-t")
        .arg(tab_path("anacrontab2"))
        .arg("-S")
        .arg(spool.as_ref())
        .output()
        .expect("Failed to execute binary");

    assert!(
        output.status.success(),
        "anacrontab2 has valid syntax and should pass -T"
    );
}

// ── Tab file validation and scheduling regressions ────────────────────────────

fn write_tab(name: &str, content: &str) -> PathBuf {
    let path = PathBuf::from(format!("/tmp/anacron-rs-integ-{name}.tab"));
    fs::write(&path, content).expect("Failed to write tab file");
    path
}

fn test_mode_succeeds(name: &str, content: &str) -> bool {
    let spool = TempSpool::new(name);
    let tab = write_tab(name, content);
    let status = binary()
        .args(["-T", "-t"])
        .arg(&tab)
        .arg("-S")
        .arg(spool.as_ref())
        .output()
        .expect("Failed to execute binary")
        .status;
    drop(fs::remove_file(tab));
    status.success()
}

#[test]
fn cli_test_mode_start_hours_range_is_bounded() {
    assert!(test_mode_succeeds(
        "hours-ok",
        "START_HOURS_RANGE=0-24\n1\t0\tjob\ttrue\n"
    ));
    assert!(!test_mode_succeeds(
        "hours-bad1",
        "START_HOURS_RANGE=30-40\n1\t0\tjob\ttrue\n"
    ));
    assert!(!test_mode_succeeds("hours-bad2", "START_HOURS_RANGE=2147483648-0\n"));
    assert!(!test_mode_succeeds("hours-bad3", "START_HOURS_RANGE=6-4294967302\n"));
}

#[test]
fn cli_test_mode_large_random_delay() {
    assert!(test_mode_succeeds("delay-max", "RANDOM_DELAY=2147483647\n"));
    assert!(!test_mode_succeeds("delay-over", "RANDOM_DELAY=2147483648\n"));
}

#[test]
fn cli_test_mode_similar_variable_names_are_plain_assignments() {
    assert!(test_mode_succeeds(
        "env-prefix",
        "RANDOM_DELAY_MAX=30m\nSTART_HOURS_RANGE_OLD=30-40\nPREFERRED_HOURS=99\n1\t0\tjob\ttrue\n"
    ));
}

#[test]
fn cli_test_mode_misspelled_period_macros_fail() {
    assert!(test_mode_succeeds("macro-ok", "@monthly\t0\tjob\ttrue\n"));
    assert!(!test_mode_succeeds("macro-bad1", "@monthlyXYZ\t0\tjob\ttrue\n"));
    assert!(!test_mode_succeeds("macro-bad2", "@bogus\t0\tjob\ttouch /tmp/x=1\n"));
}

#[test]
fn preferred_hour_applies_to_job_without_timestamp() {
    let spool = TempSpool::new("pref-hour-no-ts");
    let hour: u32 = String::from_utf8_lossy(
        &Command::new("date")
            .arg("+%H")
            .output()
            .expect("Failed to run date")
            .stdout,
    )
    .trim()
    .parse()
    .expect("Failed to parse hour");
    let marker = spool.as_ref().join("ran");
    let tab = write_tab(
        "pref-hour-no-ts",
        &format!(
            "PREFERRED_HOUR={}\n1\t0\tjob\ttouch {}\n",
            (hour + 12) % 24,
            marker.display()
        ),
    );

    let output = binary()
        .args(["-d", "-t"])
        .arg(&tab)
        .arg("-S")
        .arg(spool.as_ref())
        .output()
        .expect("Failed to execute binary");
    drop(fs::remove_file(tab));

    assert!(output.status.success());
    assert!(!marker.exists(), "Job ran outside its preferred hour");
}
