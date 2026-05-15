use crate::rng::Rng;

// ---------------------------------------------------------------------------
// Static edge-case tables — cover overflows, boundary values, and exotic chars
// ---------------------------------------------------------------------------

/// Interesting period values (the first field of an anacrontab job line).
const PERIOD_CASES: &[&str] = &[
    // Named periods — valid
    "@daily",
    "@weekly",
    "@monthly",
    "@yearly",
    "@annually",
    "@annualy", // historical backwards-compat misspelling kept in anacron-rs
    // Numeric — valid
    "0",
    "1",
    "7",
    "30",
    "365",
    "366",
    "2147483647", // i32::MAX
    "2147483648", // i32::MAX + 1
    "4294967295", // u32::MAX
    // Numeric — invalid (overflow or non-numeric)
    "4294967296",  // u32::MAX + 1 → overflow
    "18446744073709551615", // u64::MAX
    "-1",
    "-2147483648",
    "abc",
    "1.0",
    "0x1",
    "@",
    "@invalid",
    "",
    " ",
    "\t",
];

/// Interesting delay values (the second field of a job line, in minutes).
const DELAY_CASES: &[&str] = &[
    "0",
    "1",
    "5",
    "59",
    "60",
    "1440",        // 24 hours
    "2147483647",  // i32::MAX
    "2147483648",
    "4294967295",  // u32::MAX
    "4294967296",  // overflow
    "-1",
    "abc",
    "1.5",
    "",
];

/// Interesting job-identifier values (the third field of a job line).
const IDENT_CASES: &[&str] = &[
    "cron.daily",
    "cron.weekly",
    "cron.monthly",
    "job-1",
    "job_2",
    "job.3",
    "JOB",
    // Path traversal attempts
    "../../etc/passwd",
    "../etc/shadow",
    "/etc/passwd",
    // UTF-8
    "jöb",
    "工作",
    "задание",
    "😀fuzz",
    // Edge lengths
    "a",
    "ab",
    "abc",
    "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", // 255 'x'
];

/// Safe commands that will be used for job execution in run-mode fuzzing.
/// Only commands that exit quickly and produce no side-effects are listed here.
const SAFE_COMMANDS: &[&str] = &[
    "true",
    "false",
    "/bin/true",
    "/bin/false",
    "echo fuzz_output",
    "echo 'line1\\nline2'",
    "printenv HOME",
    "exit 0",
    "exit 1",
    "exit 42",
];

/// Interesting environment-variable lines for anacrontab.
const ENV_VAR_LINES: &[&str] = &[
    // RANDOM_DELAY edge cases
    "RANDOM_DELAY=0",
    "RANDOM_DELAY=1",
    "RANDOM_DELAY=30",
    "RANDOM_DELAY=4294967295",
    "RANDOM_DELAY=4294967296",
    "RANDOM_DELAY=-1",
    "RANDOM_DELAY=abc",
    "RANDOM_DELAY=",
    // START_HOURS_RANGE
    "START_HOURS_RANGE=0-23",
    "START_HOURS_RANGE=6-14",
    "START_HOURS_RANGE=23-0",   // reversed — invalid
    "START_HOURS_RANGE=0-24",   // 24 is out of range
    "START_HOURS_RANGE=abc",
    "START_HOURS_RANGE=",
    "START_HOURS_RANGE=10-10",  // start == end — invalid (end must be > start)
    // PREFERRED_HOUR
    "PREFERRED_HOUR=0",
    "PREFERRED_HOUR=10",
    "PREFERRED_HOUR=23",
    "PREFERRED_HOUR=24",        // invalid — must be < 24
    "PREFERRED_HOUR=255",
    "PREFERRED_HOUR=-1",
    "PREFERRED_HOUR=abc",
    // MAILTO — anacron-rs warns and ignores, original anacron acts on it
    "MAILTO=",
    "MAILTO=root",
    "MAILTO=root@localhost",
    // Arbitrary env vars that should be passed through
    "SHELL=/bin/sh",
    "PATH=/usr/local/bin:/usr/bin:/bin",
    "HOME=/tmp",
    "LOGNAME=fuzzer",
    // Malformed lines
    "NO_EQUALS_SIGN",
    "=value_only",
    "KEY=val=ue=with=many=equals",
    "KEY WITH SPACES=value",
];

/// Interesting spool-file byte payloads (pre-state of a timestamp file).
const SPOOL_FILE_PAYLOADS: &[&[u8]] = &[
    b"",                       // empty — treated as "never run"
    b"20260515",               // valid recent date
    b"20260515\n",             // with newline
    b"19700101",               // Unix epoch date
    b"19700101\n",
    b"20991231",               // far future
    b"99999999",               // numeric but invalid (year 9999, month 99, day 99)
    b"00000000",               // all zeros
    b"20260230",               // Feb 30 — invalid
    b"20261301",               // month 13 — invalid
    b"20260132",               // day 32 — invalid
    b"abcdefgh",               // non-numeric
    b"ABCDEFGH",
    b"2026051",                // 7 bytes — too short to read
    b"202605155",              // 9 bytes — extra byte
    b"\x00\x00\x00\x00\x00\x00\x00\x00", // null bytes
    b"\xff\xff\xff\xff\xff\xff\xff\xff",  // 0xFF bytes
    b"\xc3\xa9\xc3\xa9\xc3\xa9\xc3\xa9", // valid UTF-8 (é repeated)
    b"2026\n051",              // newline in middle
    b"20260515extra content that extends well beyond eight bytes",
];

// ---------------------------------------------------------------------------
// Test-case types
// ---------------------------------------------------------------------------

/// The mode in which both binaries are invoked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FuzzMode {
    /// `-T -t <tab>` — parse only, compare exit codes.
    ParseOnly,
    /// `-T -t <tab> <job_ids…>` — parse only with explicit job filter.
    ParseWithFilter,
    /// `-f -n -d -t <tab> -S <spool>` — run jobs immediately (safe commands only).
    RunJobs,
    /// `-u -f -d -t <tab> -S <spool>` — update timestamps without running jobs.
    UpdateOnly,
}

/// All inputs needed for one differential test run.
#[derive(Debug, Clone)]
pub struct TestCase {
    /// CLI arguments to pass to both binaries (excluding the binary name itself).
    pub args: Vec<String>,
    /// The fuzz mode that drives which args were generated.
    pub mode: FuzzMode,
    /// Pre-existing spool-file state: list of `(filename, content)`.
    pub pre_spool: Vec<(String, Vec<u8>)>,
    /// Content of the anacrontab file.
    pub tab_content: String,
}

// ---------------------------------------------------------------------------
// Anacrontab content generators
// ---------------------------------------------------------------------------

/// Builds a single valid-looking job line from the given components.
fn make_job_line(period: &str, delay: &str, ident: &str, command: &str) -> String {
    format!("{period}\t{delay}\t{ident}\t{command}\n")
}

/// Generates a random anacrontab content string using edge-case and random values.
pub fn generate_tab(rng: &mut Rng) -> String {
    let mut content = String::new();

    // Optionally add a comment header.
    if rng.next_bool() {
        content.push_str("# Fuzz-generated anacrontab\n");
    }

    // Randomly insert some env var lines.
    let env_count = rng.next_below(4);
    for _ in 0..env_count {
        if let Some(env_line) = rng.choose(ENV_VAR_LINES) {
            content.push_str(env_line);
            content.push('\n');
        }
    }

    // Generate between 1 and 5 job lines.
    let job_count = rng.next_below(5).saturating_add(1);
    for _ in 0..job_count {
        let period = pick_str(rng, PERIOD_CASES);
        let delay = pick_str(rng, DELAY_CASES);
        let ident = pick_ident(rng);
        let command = pick_command(rng);
        let line = make_job_line(period, delay, ident, command);
        content.push_str(&line);

        // Sometimes add an env var between jobs.
        if rng.next_bool()
            && let Some(env_line) = rng.choose(ENV_VAR_LINES)
        {
            content.push_str(env_line);
            content.push('\n');
        }
    }

    // Occasionally append interesting trailing content.
    match rng.next_below(5) {
        0 => content.push('\n'),
        1 => content.push_str("# trailing comment\n"),
        2 => content.push_str("invalid line without enough fields\n"),
        _ => {}
    }

    content
}

/// Generates a minimal anacrontab that is always syntactically valid.
///
/// Used for modes that rely on job execution to keep tests focused on a known-good tab.
pub fn generate_valid_tab(rng: &mut Rng) -> String {
    let mut content = String::from("MAILTO=\nSHELL=/bin/sh\n");
    let job_count = rng.next_below(3).saturating_add(1);
    for idx in 0..job_count {
        let period = match rng.next_below(4) {
            0 => "@daily",
            1 => "@weekly",
            2 => "1",
            _ => "7",
        };
        let delay = match rng.next_below(4) {
            0 => "0",
            1 => "1",
            2 => "5",
            _ => "10",
        };
        let ident = format!("fuzz-job-{idx}");
        let command = pick_safe_command(rng);
        content.push_str(&make_job_line(period, delay, &ident, command));
    }
    content
}

// ---------------------------------------------------------------------------
// Spool-state generators
// ---------------------------------------------------------------------------

/// Generates a random pre-existing spool state for a given set of job identifiers.
pub fn generate_pre_spool(rng: &mut Rng, job_idents: &[String]) -> Vec<(String, Vec<u8>)> {
    let mut spool = Vec::new();
    for ident in job_idents {
        // Only pre-populate some of the spool files.
        if rng.next_bool() {
            let payload = pick_spool_payload(rng);
            spool.push((ident.clone(), payload.to_vec()));
        }
    }
    // Occasionally add a spool file for a job that is NOT in the tab.
    if rng.next_bool() {
        let phantom = format!("ghost-job-{}", rng.next_u64());
        let payload = pick_spool_payload(rng);
        spool.push((phantom, payload.to_vec()));
    }
    spool
}

// ---------------------------------------------------------------------------
// CLI-argument generators
// ---------------------------------------------------------------------------

/// Generates a `ParseOnly` test case.
pub fn gen_parse_only(rng: &mut Rng) -> TestCase {
    let tab_content = generate_tab(rng);
    let args = vec![
        String::from("-T"),
        String::from("-t"),
        String::from("TABFILE"), // placeholder replaced by the runner
    ];
    TestCase { args, mode: FuzzMode::ParseOnly, pre_spool: Vec::new(), tab_content }
}

/// Generates a `ParseWithFilter` test case.
pub fn gen_parse_with_filter(rng: &mut Rng) -> TestCase {
    let tab_content = generate_tab(rng);
    let mut args = vec![
        String::from("-T"),
        String::from("-t"),
        String::from("TABFILE"),
    ];
    // Add 1–3 random job-name filters (may or may not exist in the tab).
    let filter_count = rng.next_below(3).saturating_add(1);
    for _ in 0..filter_count {
        args.push(pick_ident(rng).to_string());
    }
    TestCase { args, mode: FuzzMode::ParseWithFilter, pre_spool: Vec::new(), tab_content }
}

/// Generates a `RunJobs` test case using only safe commands.
pub fn gen_run_jobs(rng: &mut Rng) -> TestCase {
    let tab_content = generate_valid_tab(rng);
    let idents = extract_idents(&tab_content);
    let pre_spool = generate_pre_spool(rng, &idents);
    let mut args = vec![
        String::from("-f"),
        String::from("-n"),
        String::from("-d"),
        String::from("-t"),
        String::from("TABFILE"),
        String::from("-S"),
        String::from("SPOOLDIR"),
    ];
    if rng.next_bool() {
        args.push(String::from("-s"));
    }
    TestCase { args, mode: FuzzMode::RunJobs, pre_spool, tab_content }
}

/// Generates an `UpdateOnly` test case.
pub fn gen_update_only(rng: &mut Rng) -> TestCase {
    let tab_content = generate_tab(rng);
    let idents = extract_idents(&tab_content);
    let pre_spool = generate_pre_spool(rng, &idents);
    let mut args = vec![
        String::from("-u"),
        String::from("-f"),
        String::from("-d"),
        String::from("-t"),
        String::from("TABFILE"),
        String::from("-S"),
        String::from("SPOOLDIR"),
    ];
    // Optionally add serialise flag.
    if rng.next_bool() {
        args.push(String::from("-s"));
    }
    TestCase { args, mode: FuzzMode::UpdateOnly, pre_spool, tab_content }
}

/// Generates a random test case from one of the four modes.
pub fn gen_test_case(rng: &mut Rng) -> TestCase {
    match rng.next_below(4) {
        0 => gen_parse_only(rng),
        1 => gen_parse_with_filter(rng),
        2 => gen_run_jobs(rng),
        _ => gen_update_only(rng),
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Picks a string from a static slice, falling back to `""` if the slice is empty.
fn pick_str<'slice>(rng: &mut Rng, choices: &'slice [&'slice str]) -> &'slice str {
    rng.choose(choices).copied().unwrap_or("")
}

/// Picks an identifier, mixing edge-case values with simple generated ones.
fn pick_ident(rng: &mut Rng) -> &'static str {
    // 30 % of the time pick an edge-case identifier; otherwise pick a simple one.
    if rng.next_below(10) < 3_usize {
        pick_str(rng, IDENT_CASES)
    } else {
        // Use a handful of stable, reusable identifiers for more realistic coverage.
        pick_str(
            rng,
            &[
                "cron.daily",
                "cron.weekly",
                "cron.monthly",
                "cron.hourly",
                "backup",
                "cleanup",
                "report",
            ],
        )
    }
}

/// Picks a safe command for run-mode fuzzing.
fn pick_safe_command(rng: &mut Rng) -> &'static str {
    pick_str(rng, SAFE_COMMANDS)
}

/// Picks any command (including safe ones — only safe commands are in the table).
fn pick_command(rng: &mut Rng) -> &'static str {
    pick_safe_command(rng)
}

/// Picks a spool-file payload from the edge-case table.
fn pick_spool_payload<'payloads>(rng: &mut Rng) -> &'payloads [u8] {
    rng.choose(SPOOL_FILE_PAYLOADS).copied().unwrap_or(b"")
}

/// Extracts all job identifiers from an anacrontab string.
///
/// Identifiers are the third whitespace-separated token on non-comment, non-empty lines that
/// look like job lines (start with a period specifier or digit).
pub fn extract_idents(tab: &str) -> Vec<String> {
    let mut idents = Vec::new();
    for line in tab.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        let mut fields = trimmed.split_whitespace();
        // First field: period (@daily, @weekly, or a number).
        let Some(period) = fields.next() else { continue };
        let looks_like_job =
            period.starts_with('@') || period.chars().next().is_some_and(|ch| ch.is_ascii_digit());
        if !looks_like_job {
            continue;
        }
        // Second field: delay (skip it).
        if fields.next().is_none() {
            continue;
        }
        // Third field: identifier.
        if let Some(ident) = fields.next() {
            idents.push(ident.to_string());
        }
    }
    idents
}

#[cfg(test)]
mod tests {
    use super::{Rng, extract_idents, gen_parse_only, gen_run_jobs, gen_update_only, generate_tab};

    #[test]
    fn test_generate_tab_not_empty() {
        let mut rng = Rng::new(1);
        let tab = generate_tab(&mut rng);
        assert!(!tab.is_empty());
    }

    #[test]
    fn test_gen_parse_only_has_t_flag() {
        let mut rng = Rng::new(2);
        let case = gen_parse_only(&mut rng);
        assert!(case.args.contains(&String::from("-T")));
        assert!(case.args.contains(&String::from("-t")));
    }

    #[test]
    fn test_gen_update_only_has_flags() {
        let mut rng = Rng::new(3);
        let case = gen_update_only(&mut rng);
        assert!(case.args.contains(&String::from("-u")));
        assert!(case.args.contains(&String::from("-f")));
        assert!(case.args.contains(&String::from("-d")));
    }

    #[test]
    fn test_gen_run_jobs_has_flags() {
        let mut rng = Rng::new(4);
        let case = gen_run_jobs(&mut rng);
        assert!(case.args.contains(&String::from("-f")));
        assert!(case.args.contains(&String::from("-n")));
        assert!(case.args.contains(&String::from("-d")));
    }

    #[test]
    fn test_extract_idents() {
        let tab = "# comment\n@daily\t5\tmyjob\ttrue\n7\t10\tcron.weekly\ttrue\n";
        let idents = extract_idents(tab);
        assert_eq!(idents, vec!["myjob", "cron.weekly"]);
    }

    #[test]
    fn test_generate_many_tabs_do_not_panic() {
        let mut rng = Rng::new(42);
        for _ in 0_u32..500_u32 {
            let _ = generate_tab(&mut rng);
        }
    }
}
