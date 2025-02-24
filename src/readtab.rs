use std::cmp::Ordering;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use regex::Regex;
use rand::prelude::*;

// Use Nom?

/// Stub for a "die" function that aborts the program with an error message.
fn die(message: &str) -> ! {
    eprintln!("{}", message);
    std::process::exit(1);
}

/// Stub for "complain" that logs an error but continues.
fn complain(message: &str) {
    eprintln!("{}", message);
}

/// Stub for debug logging (like the `Debug` macro in the C code).
fn debug_log(message: &str) {
    #[cfg(debug_assertions)]
    eprintln!("{}", message);
}

/// Environment variable record
#[derive(Debug, Clone)]
pub struct EnvRec {
    /// For example, "VAR=value"
    pub assign: String,
}

/// Job record, akin to `job_rec` in the C code
#[derive(Debug, Clone)]
pub struct JobRec {
    pub period: i32,
    pub named_period: i32,
    pub delay: i32,
    pub tab_line: i32,
    pub ident: String,
    pub arg_num: i32,
    pub command: String,
    pub job_pid: i32,
    /// Store which environment assignments were active *before* this job
    pub prev_env_count: usize,
}

/// Primary struct that encapsulates anacrontab parsing state
pub struct AnacronTab {

    /// We collect environment records in a vector instead of a linked list.
    pub env_recs: Vec<EnvRec>,

    /// We collect job records in a vector instead of a linked list.
    pub jobs: Vec<JobRec>,

    /// For matching job identifiers from command line (like `job_args` in C).
    pub job_args: Vec<String>,

    /// Equivalent to `job_nargs`.
    pub job_nargs: usize,

    /// The random “extra” delay used in the logic.
    pub random_number: i32,

    /// START_HOURS_RANGE
    pub range_start: i32,
    pub range_stop: i32,

    /// PREFERRED_HOUR
    pub preferred_hour: i32,

    /// Keep track of current line number for error messages.
    pub line_num: i32,
}

impl AnacronTab {
    /// Create a new parser with typical defaults.
    pub fn new(anacrontab_path: &str) -> Self {
        AnacronTab {
            env_recs: Vec::new(),
            jobs: Vec::new(),
            job_args: Vec::new(),
            job_nargs: 0,
            random_number: 0,
            range_start: 0,
            range_stop: 0,
            preferred_hour: -1,
            line_num: 0,
        }
    }

    /// Main function to read the anacrontab file line by line and parse it.
    pub fn read_tab(&mut self) {
        let path = Path::new(&self.anacrontab_path);
        let file = match File::open(path) {
            Ok(f) => f,
            Err(e) => die(&format!("Error opening {}: {}", self.anacrontab_path, e)),
        };

        let reader = BufReader::new(file);

        // Read line by line
        for line_result in reader.lines() {
            match line_result {
                Ok(mut line) => {
                    self.line_num += 1;
                    // Collapse backslash-newline logic if desired, or
                    // just parse lines as is. The original C code
                    // merges lines ending with a backslash.
                    self.parse_tab_line(&mut line);
                }
                Err(e) => {
                    die(&format!("Error reading {}: {}", self.anacrontab_path, e));
                }
            }
        }
    }

    /// Parse a single line from the anacrontab.
    fn parse_tab_line(&mut self, line: &mut String) {
        // Trim leading and trailing whitespace
        let trimmed = line.trim();
        // 1) Check for empty or comment line
        if trimmed.is_empty() || trimmed.starts_with('#') {
            debug_log(&format!("line {} empty/comment", self.line_num));
            return;
        }

        // 2) Try to parse environment assignment:  VAR=VALUE
        //    Regex: ^\s*([^ \t=]+)\s*=(.*)$
        //    We’ll do something simpler with capturing groups.
        let re_env = Regex::new(r"^([^=]+)=(.*)$").unwrap();
        if let Some(caps) = re_env.captures(trimmed) {
            let env_var = caps.get(1).unwrap().as_str().trim();
            let value = caps.get(2).unwrap().as_str().trim();

            // Check for special environment variables
            if env_var == "START_HOURS_RANGE" {
                let re_range = Regex::new(r"^(\d+)-(\d+)$").unwrap();
                if let Some(rc) = re_range.captures(value) {
                    let from = rc.get(1).unwrap().as_str().parse::<i32>().unwrap();
                    let to = rc.get(2).unwrap().as_str().parse::<i32>().unwrap();
                    if to < from {
                        complain(&format!(
                            "Invalid range {}-{} on line {}, ignoring.",
                            from, to, self.line_num
                        ));
                    } else {
                        self.range_start = from;
                        self.range_stop = to;
                        debug_log(&format!(
                            "Jobs will start in the {:02}:00-{:02}:00 range.",
                            from, to
                        ));
                    }
                } else {
                    complain(&format!(
                        "Invalid START_HOURS_RANGE {} on line {}, ignoring.",
                        value, self.line_num
                    ));
                }
            } else if env_var == "RANDOM_DELAY" {
                let re_num = Regex::new(r"^(\d+)$").unwrap();
                if let Some(num_caps) = re_num.captures(value) {
                    let max_rand = num_caps.get(1).unwrap().as_str().parse::<i32>().unwrap();
                    let mut rng = thread_rng();
                    self.random_number = rng.gen_range(0..=max_rand);
                    debug_log(&format!("Randomized delay set: {}", self.random_number));
                } else {
                    complain(&format!(
                        "Invalid RANDOM_DELAY {} on line {}, ignoring.",
                        value, self.line_num
                    ));
                }
            } else if env_var == "PREFERRED_HOUR" {
                let re_num = Regex::new(r"^(\d+)$").unwrap();
                if let Some(num_caps) = re_num.captures(value) {
                    let val = num_caps.get(1).unwrap().as_str().parse::<i32>().unwrap();
                    if val < 0 || val > 24 {
                        complain(&format!(
                            "Invalid PREFERRED_HOUR {} on line {}, ignoring.",
                            val, self.line_num
                        ));
                    } else {
                        self.preferred_hour = val;
                        debug_log(&format!("preferred_hour set: {}", val));
                    }
                } else {
                    complain(&format!(
                        "Invalid PREFERRED_HOUR {} on line {}, ignoring.",
                        value, self.line_num
                    ));
                }
            }

            // Register the environment variable in the global store anyway
            self.register_env(env_var, value);
            return;
        }

        // 3) Try to parse numeric period job:
        //    ^([0-9]+)\s+([0-9]+)\s+([^ \t/]+)\s+(.+)$
        let re_num_job =
            Regex::new(r"^(\d+)\s+(\d+)\s+(\S+)\s+(.*)$").unwrap();
        if let Some(caps) = re_num_job.captures(trimmed) {
            let periods = caps.get(1).unwrap().as_str();
            let delays = caps.get(2).unwrap().as_str();
            let ident = caps.get(3).unwrap().as_str();
            let command = caps.get(4).unwrap().as_str();
            self.register_job(periods, delays, ident, command);
            return;
        }

        // 4) Try to parse named period job:
        //    ^(@\S+)\s+(\d+)\s+(\S+)\s+(.*)$
        let re_named_job =
            Regex::new(r"^(@\S+)\s+(\d+)\s+(\S+)\s+(.*)$").unwrap();
        if let Some(caps) = re_named_job.captures(trimmed) {
            let periods = caps.get(1).unwrap().as_str();
            let delays = caps.get(2).unwrap().as_str();
            let ident = caps.get(3).unwrap().as_str();
            let command = caps.get(4).unwrap().as_str();
            self.register_period_job(periods, delays, ident, command);
            return;
        }

        // If we got here, it's invalid syntax.
        complain(&format!(
            "Invalid syntax in {} on line {} - skipping this line",
            self.anacrontab_path, self.line_num
        ));
    }

    /// Store the environment assignment "env_var=value"
    fn register_env(&mut self, env_var: &str, value: &str) {
        if env_var.is_empty() {
            return;
        }
        let assign = format!("{}={}", env_var, value);
        let er = EnvRec { assign };
        self.env_recs.push(er);
        debug_log(&format!("on line {}: {}", self.line_num, self.env_recs.last().unwrap().assign));
    }

    /// Parse string as i32, return -1 if out of range or invalid
    fn conv2int(&self, s: &str) -> i32 {
        match s.parse::<i64>() {
            Ok(val) if val >= 0 && val <= i32::MAX as i64 => val as i32,
            _ => -1,
        }
    }

    /// Return the command-line-argument number referring to this job-identifier.
    /// If not specified, return -1.
    fn job_arg_num(&self, ident: &str) -> i32 {
        for (i, pattern) in self.job_args.iter().enumerate() {
            // Simple pattern matching with shell-like wildcards might be done with `glob` or `regex`.
            // Here we do a naive equality check, or you can adapt with e.g. `wildmatch`.
            if pattern == ident {
                return i as i32;
            }
        }
        -1
    }

    /// Store a job definition (numeric period)
    fn register_job(&mut self, periods: &str, delays: &str, ident: &str, command: &str) {
        let period = self.conv2int(periods);
        let mut delay = self.conv2int(delays);
        if period < 0 || delay < 0 {
            complain(&format!(
                "{}: number out of range on line {}, skipping",
                self.anacrontab_path, self.line_num
            ));
            return;
        }

        // Add the random component
        delay += self.random_number;

        let j = JobRec {
            period,
            named_period: 0,
            delay,
            tab_line: self.line_num,
            ident: ident.to_string(),
            arg_num: self.job_arg_num(ident),
            command: command.to_string(),
            job_pid: 0,
            mailer_pid: 0,
            prev_env_count: self.env_recs.len(),
        };

        debug_log(&format!(
            "Read job - period={}, delay={}, ident={}, command={}",
            j.period, j.delay, j.ident, j.command
        ));
        self.jobs.push(j);
    }

    /// Store a job definition (named period, e.g. @monthly)
    fn register_period_job(&mut self, periods: &str, delays: &str, ident: &str, command: &str) {
        let mut delay = self.conv2int(delays);
        if delay < 0 {
            complain(&format!(
                "{}: number out of range on line {}, skipping",
                self.anacrontab_path, self.line_num
            ));
            return;
        }

        delay += self.random_number;

        let named_period = if periods.starts_with("@monthly") {
            1
        } else if periods.starts_with("@yearly")
            || periods.starts_with("@annually")
            || periods.starts_with("@annualy")  // backwards-compat misspelling
        {
            2
        } else if periods.starts_with("@daily") {
            3
        } else if periods.starts_with("@weekly") {
            4
        } else {
            complain(&format!(
                "{}: Unknown named period on line {}, skipping",
                self.anacrontab_path, self.line_num
            ));
            return;
        };

        let j = JobRec {
            period: 0,
            named_period,
            delay,
            tab_line: self.line_num,
            ident: ident.to_string(),
            arg_num: self.job_arg_num(ident),
            command: command.to_string(),
            job_pid: 0,
            mailer_pid: 0,
            prev_env_count: self.env_recs.len(),
        };

        debug_log(&format!(
            "Read job - named_period={}, delay={}, ident={}, command={}",
            j.named_period, j.delay, j.ident, j.command
        ));
        self.jobs.push(j);
    }

    /// Sort jobs in the order of execution. The C code sorts primarily by:
    ///  - `arg_num` if “now” is set (stubbed out here).
    ///  - `delay`
    ///  - `tab_line`
    ///
    /// Adjust or remove the `now` logic as needed; here we just do the direct ordering.
    pub fn arrange_jobs(&mut self) {
        // Filter or keep as is, depending on your “consider_job” logic or
        // any “update_only / testing_only” checks in your original code.
        // Here, we keep *all* for demonstration.
        self.jobs.sort_by(|j1, j2| {
            // If you had “now” logic, you might do:
            // if now != 0 { ... compare by arg_num ... }

            // Compare by delay first
            match j1.delay.cmp(&j2.delay) {
                Ordering::Equal => {
                    // If delay is equal, compare by line order
                    j1.tab_line.cmp(&j2.tab_line)
                }
                other => other,
            }
        });
    }
}
