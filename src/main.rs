use std::cmp::Ordering;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Local, Timelike};
use glob::Pattern;
use nix::unistd::daemon;
use rand::Rng;
use regex::Regex;

const FAILURE_EXIT: i32 = 1;
const ANACRONTAB_DEFAULT: &str = "/etc/anacrontab";
const ANACRON_SPOOL_DIR_DEFAULT: &str = "/var/spool/anacron";

#[derive(Debug, Clone)]
struct Opts {
    serialize: bool,
    force: bool,
    update_only: bool,
    now: bool,
    no_daemon: bool,
    quiet: bool,
    testing_only: bool,
    anacrontab: String,
    spooldir: String,
    job_args: Vec<String>,
}

#[derive(Debug, Clone)]
struct EnvRec {
    assign: String,
}

#[derive(Debug)]
struct JobRec {
    period: i32,
    named_period: i32,
    delay: i32,
    ident: String,
    command: String,
    tab_line: i32,
    arg_num: i32,
    prev_env_idx: Option<usize>,
    timestamp_file: Option<File>,
    job_child: Option<Child>,
}

#[derive(Debug)]
struct State {
    opts: Opts,
    program_name: String,
    in_background: bool,
    complaints: i32,
    start_sec: i64,
    year: i32,
    month: i32,
    day_of_month: i32,
    day_now: i32,
    range_start: i32,
    range_stop: i32,
    preferred_hour: i32,
    random_delay: i32,
    envs: Vec<EnvRec>,
    jobs: Vec<JobRec>,
    arranged_jobs: Vec<usize>,
}

impl State {
    fn explain(&self, msg: &str) {
        if !self.in_background && !self.opts.quiet {
            eprintln!("{msg}");
        }
    }

    fn complain(&mut self, msg: &str) {
        if !self.in_background {
            eprintln!("{}: {msg}", self.program_name);
        }
        self.complaints += 1;
    }

    fn die(&mut self, msg: &str) -> ! {
        self.complain(msg);
        if !self.in_background {
            eprintln!("{}: Aborted", self.program_name);
        }
        process::exit(FAILURE_EXIT);
    }
}

fn print_version() {
    println!(
        "Anacron (Rust port)\nCopyright (C) 1998  Itai Tzur <itzur@actcom.co.il>\nCopyright (C) 1999  Sean 'Shaleh' Perry <shaleh@debian.org>\nCopyright (C) 2004  Pascal Hakim <pasc@redellipse.net>"
    );
}

fn print_usage(program_name: &str) {
    println!("Usage:");
    println!(" {program_name} [options] [job] ...");
    println!(" {program_name} -T [-t anacrontab-file]");
    println!("\nOptions:");
    println!(" -s         Serialize execution of jobs");
    println!(" -f         Force execution of jobs, even before their time");
    println!(" -n         Run jobs with no delay, implies -s");
    println!(" -d         Don't fork to the background");
    println!(" -q         Suppress stderr messages, only applicable with -d");
    println!(" -u         Update the timestamps without actually running anything");
    println!(" -V         Print version information");
    println!(" -h         Print this message");
    println!(" -t <file>  Use alternative anacrontab");
    println!(" -T         Test an anacrontab");
    println!(" -S <dir>   Select a different spool directory");
}

fn parse_opts(args: Vec<OsString>, program_name: &str) -> Result<Opts, String> {
    let mut serialize = false;
    let mut force = false;
    let mut update_only = false;
    let mut now = false;
    let mut no_daemon = false;
    let mut quiet = false;
    let mut testing_only = false;
    let mut anacrontab = None::<String>;
    let mut spooldir = None::<String>;
    let mut i = 1usize;
    let mut job_args: Vec<String> = Vec::new();

    while i < args.len() {
        let s = args[i]
            .to_str()
            .ok_or_else(|| "invalid utf-8 argument".to_string())?;
        if s == "--" {
            i += 1;
            break;
        }
        if !s.starts_with('-') || s == "-" {
            break;
        }

        let mut chars = s[1..].chars().peekable();
        while let Some(opt) = chars.next() {
            match opt {
                's' => serialize = true,
                'f' => force = true,
                'u' => update_only = true,
                'n' => {
                    now = true;
                    serialize = true;
                }
                'd' => no_daemon = true,
                'q' => quiet = true,
                'T' => testing_only = true,
                'V' => {
                    print_version();
                    process::exit(0);
                }
                'h' => {
                    print_usage(program_name);
                    process::exit(0);
                }
                't' | 'S' => {
                    let attached = chars.collect::<String>();
                    let val = if !attached.is_empty() {
                        attached
                    } else {
                        i += 1;
                        if i >= args.len() {
                            return Err(format!(
                                "{program_name}: option -{opt} requires an argument"
                            ));
                        }
                        args[i]
                            .to_str()
                            .ok_or_else(|| format!("{program_name}: invalid utf-8 argument"))?
                            .to_string()
                    };
                    if opt == 't' {
                        anacrontab = Some(val);
                    } else {
                        spooldir = Some(val);
                    }
                    break;
                }
                _ => {
                    return Err(format!("{program_name}: invalid option: {opt}"));
                }
            }
        }
        i += 1;
    }

    while i < args.len() {
        let s = args[i]
            .to_str()
            .ok_or_else(|| "invalid utf-8 job argument".to_string())?;
        job_args.push(s.to_string());
        i += 1;
    }
    if job_args.is_empty() {
        job_args.push("*".to_string());
    }

    Ok(Opts {
        serialize,
        force,
        update_only,
        now,
        no_daemon,
        quiet,
        testing_only,
        anacrontab: anacrontab.unwrap_or_else(|| ANACRONTAB_DEFAULT.to_string()),
        spooldir: spooldir.unwrap_or_else(|| ANACRON_SPOOL_DIR_DEFAULT.to_string()),
        job_args,
    })
}

fn day_num(year: i32, month: i32, day: i32) -> Option<i32> {
    if year < 1 || month < 1 || month > 12 || day < 1 {
        return None;
    }
    let leap = is_leap(year);
    let days_in_month = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let max_day = if month == 2 && leap {
        29
    } else {
        days_in_month[(month - 1) as usize]
    };
    if day > max_day {
        return None;
    }

    let i = year - 1;
    let mut dn = (i * 365) + ((i / 4) - (i / 100) + (i / 400));
    for m in 1..month {
        dn += days_in_month[(m - 1) as usize];
    }
    if month > 2 && leap {
        dn += 1;
    }
    dn += day;
    Some(dn)
}

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_this_month() -> i32 {
    let now = Local::now();
    match now.month() {
        2 => {
            if is_leap(now.year()) {
                29
            } else {
                28
            }
        }
        m => [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize],
    }
}

fn days_last_month() -> i32 {
    let now = Local::now();
    let month = now.month();
    if month == 1 {
        31
    } else if month == 3 {
        if is_leap(now.year()) { 29 } else { 28 }
    } else {
        [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(month - 2) as usize]
    }
}

fn days_this_year() -> i32 {
    if is_leap(Local::now().year()) {
        366
    } else {
        365
    }
}

fn days_last_year() -> i32 {
    if is_leap(Local::now().year() - 1) {
        366
    } else {
        365
    }
}

fn read_tab_lines(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    let mut prev: Option<char> = None;

    for c in content.chars() {
        if c == '\n' && prev != Some('\\') {
            if let Some(p) = prev.take() {
                line.push(p);
            }
            out.push(line.clone());
            line.clear();
            continue;
        }

        if !(prev == Some('\\') && c == '\n') {
            if let Some(p) = prev.take() {
                if p == '\n' {
                    line.push(' ');
                } else {
                    line.push(p);
                }
            }
        }
        prev = Some(c);
    }

    if let Some(p) = prev {
        line.push(p);
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

fn job_arg_num(job_args: &[String], ident: &str) -> i32 {
    for (idx, pat) in job_args.iter().enumerate() {
        if Pattern::new(pat).is_ok_and(|p| p.matches(ident)) {
            return idx as i32;
        }
    }
    -1
}

fn parse_tab_line(state: &mut State, line_no: i32, line: &str, rx: &RegexSet) {
    if rx.empty.is_match(line) {
        return;
    }

    if let Some(caps) = rx.env.captures(line) {
        let env_var = caps.get(1).map(|m| m.as_str()).unwrap_or_default();
        let value = caps.get(2).map(|m| m.as_str()).unwrap_or_default();

        if env_var == "START_HOURS_RANGE" {
            if let Some(c) = rx.range.captures(value) {
                let from = c
                    .get(1)
                    .and_then(|m| m.as_str().parse::<i32>().ok())
                    .unwrap_or(-1);
                let to = c
                    .get(2)
                    .and_then(|m| m.as_str().parse::<i32>().ok())
                    .unwrap_or(-1);
                if to >= from {
                    state.range_start = from;
                    state.range_stop = to;
                } else {
                    state.range_start = 0;
                    state.range_stop = 0;
                    state.complain(&format!(
                        "Invalid syntax in {} on line {} - skipping this line",
                        state.opts.anacrontab, line_no
                    ));
                }
            } else {
                state.complain(&format!(
                    "Invalid syntax in {} on line {} - skipping this line",
                    state.opts.anacrontab, line_no
                ));
            }
        } else if env_var == "RANDOM_DELAY" {
            if let Some(c) = rx.int.captures(value) {
                if let Some(max) = c.get(1).and_then(|m| m.as_str().parse::<u32>().ok()) {
                    let mut rng = rand::rng();
                    let r = rng.random_range(0..=max);
                    state.random_delay = r.min(i32::MAX as u32) as i32;
                }
            }
        } else if env_var == "PREFERRED_HOUR" {
            if let Some(c) = rx.int.captures(value) {
                if let Some(hour) = c.get(1).and_then(|m| m.as_str().parse::<i32>().ok()) {
                    if (0..=24).contains(&hour) {
                        state.preferred_hour = hour;
                    } else {
                        state.preferred_hour = -1;
                    }
                }
            }
        }

        state.envs.push(EnvRec {
            assign: format!("{env_var}={value}"),
        });
        return;
    }

    if let Some(caps) = rx.job.captures(line) {
        let period = caps
            .get(1)
            .and_then(|m| m.as_str().parse::<i32>().ok())
            .unwrap_or(-1);
        let delay = caps
            .get(2)
            .and_then(|m| m.as_str().parse::<i32>().ok())
            .unwrap_or(-1);
        let ident = caps
            .get(3)
            .map(|m| m.as_str())
            .unwrap_or_default()
            .to_string();
        let command = caps
            .get(4)
            .map(|m| m.as_str())
            .unwrap_or_default()
            .to_string();

        if period < 0 || delay < 0 {
            state.complain(&format!(
                "{}: number out of range on line {}, skipping",
                state.opts.anacrontab, line_no
            ));
            return;
        }

        state.jobs.push(JobRec {
            period,
            named_period: 0,
            delay: delay.saturating_add(state.random_delay),
            ident: ident.clone(),
            command,
            tab_line: line_no,
            arg_num: job_arg_num(&state.opts.job_args, &ident),
            prev_env_idx: if state.envs.is_empty() {
                None
            } else {
                Some(state.envs.len() - 1)
            },
            timestamp_file: None,
            job_child: None,
        });
        return;
    }

    if let Some(caps) = rx.pjob.captures(line) {
        let named = match caps.get(1).map(|m| m.as_str()).unwrap_or_default() {
            "@monthly" => 1,
            "@yearly" | "@annually" | "@annualy" => 2,
            "@daily" => 3,
            "@weekly" => 4,
            _ => {
                state.complain(&format!(
                    "{}: Unknown named period on line {}, skipping",
                    state.opts.anacrontab, line_no
                ));
                return;
            }
        };
        let delay = caps
            .get(2)
            .and_then(|m| m.as_str().parse::<i32>().ok())
            .unwrap_or(-1);
        if delay < 0 {
            state.complain(&format!(
                "{}: number out of range on line {}, skipping",
                state.opts.anacrontab, line_no
            ));
            return;
        }
        let ident = caps
            .get(3)
            .map(|m| m.as_str())
            .unwrap_or_default()
            .to_string();
        let command = caps
            .get(4)
            .map(|m| m.as_str())
            .unwrap_or_default()
            .to_string();

        state.jobs.push(JobRec {
            period: 0,
            named_period: named,
            delay: delay.saturating_add(state.random_delay),
            ident: ident.clone(),
            command,
            tab_line: line_no,
            arg_num: job_arg_num(&state.opts.job_args, &ident),
            prev_env_idx: if state.envs.is_empty() {
                None
            } else {
                Some(state.envs.len() - 1)
            },
            timestamp_file: None,
            job_child: None,
        });
        return;
    }

    state.complain(&format!(
        "Invalid syntax in {} on line {} - skipping this line",
        state.opts.anacrontab, line_no
    ));
}

struct RegexSet {
    empty: Regex,
    env: Regex,
    job: Regex,
    pjob: Regex,
    range: Regex,
    int: Regex,
}

fn read_tab(state: &mut State, original_cwd: &Path) {
    let tab_path = if Path::new(&state.opts.anacrontab).is_absolute() {
        PathBuf::from(&state.opts.anacrontab)
    } else {
        original_cwd.join(&state.opts.anacrontab)
    };

    let content = fs::read_to_string(&tab_path).unwrap_or_else(|e| {
        state.die(&format!("Error opening {}: {e}", state.opts.anacrontab));
    });

    let rx = RegexSet {
        empty: Regex::new(r"^[ \t]*($|#)").unwrap(),
        env: Regex::new(r"^[ \t]*([^ \t=]+)[ \t]*=(.*)$").unwrap(),
        job: Regex::new(
            r"^[ \t]*([[:digit:]]+)[ \t]+([[:digit:]]+)[ \t]+([^ \t/]+)[ \t]+([^ \t].*)$",
        )
        .unwrap(),
        pjob: Regex::new(r"^[ \t]*(@[^ \t]+)[ \t]+([[:digit:]]+)[ \t]+([^ \t/]+)[ \t]+([^ \t].*)$")
            .unwrap(),
        range: Regex::new(r"^([[:digit:]]+)-([[:digit:]]+)$").unwrap(),
        int: Regex::new(r"^([[:digit:]]+)$").unwrap(),
    };

    for (idx, line) in read_tab_lines(&content).into_iter().enumerate() {
        parse_tab_line(state, idx as i32 + 1, &line, &rx);
    }
}

fn lock_file(fd: RawFd) -> std::io::Result<bool> {
    let mut lock = libc::flock {
        l_type: libc::F_WRLCK as i16,
        l_whence: libc::SEEK_SET as i16,
        l_start: 0,
        l_len: 0,
        l_pid: 0,
    };
    // SAFETY: valid pointer and fd.
    let r = unsafe { libc::fcntl(fd, libc::F_SETLK, &mut lock) };
    if r != -1 {
        Ok(true)
    } else {
        let err = std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or_default();
        if err == libc::EACCES || err == libc::EAGAIN {
            Ok(false)
        } else {
            Err(std::io::Error::from_raw_os_error(err))
        }
    }
}

fn consider_job(state: &mut State, idx: usize) -> bool {
    let ident = state.jobs[idx].ident.clone();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&ident)
        .unwrap_or_else(|e| {
            state.die(&format!("Can't open timestamp file for job {}: {e}", ident))
        });

    let _ = nix::sys::stat::fchmod(&file, nix::sys::stat::Mode::from_bits_truncate(0o600));

    let mut ts = [0u8; 8];
    let mut file = file;
    let b = file.read(&mut ts).unwrap_or_else(|e| {
        state.die(&format!("Error reading timestamp file {}: {e}", ident));
    });

    if !state.opts.force && b == 8 {
        let ts_str = String::from_utf8_lossy(&ts);
        let dn = if ts_str.len() == 8 {
            let y = ts_str[0..4].parse::<i32>().ok();
            let m = ts_str[4..6].parse::<i32>().ok();
            let d = ts_str[6..8].parse::<i32>().ok();
            match (y, m, d) {
                (Some(y), Some(m), Some(d)) => day_num(y, m, d).unwrap_or(0),
                _ => 0,
            }
        } else {
            0
        };

        let day_delta = state.day_now - dn;
        if day_delta >= 0 && day_delta < state.jobs[idx].period {
            return false;
        }

        if state.jobs[idx].named_period != 0 {
            let (period, bypass) = match state.jobs[idx].named_period {
                1 => (days_last_month(), days_this_month()),
                2 => (days_last_year(), days_this_year()),
                3 => (1, 1),
                4 => (7, 7),
                _ => state.die(&format!(
                    "Unknown named period for {} ({})",
                    state.jobs[idx].ident, state.jobs[idx].named_period
                )),
            };
            if day_delta < period && day_delta != bypass {
                return false;
            }
        }

        let jobtime = state.start_sec + i64::from(state.jobs[idx].delay) * 60;
        let tm = chrono::DateTime::<chrono::Local>::from(
            UNIX_EPOCH + Duration::from_secs(jobtime.max(0) as u64),
        );
        if !state.opts.now && state.preferred_hour != -1 && tm.hour() as i32 != state.preferred_hour
        {
            return false;
        }
        if !state.opts.now
            && state.range_start != -1
            && state.range_stop != -1
            && ((tm.hour() as i32) < state.range_start || (tm.hour() as i32) >= state.range_stop)
        {
            return false;
        }
    }

    match lock_file(file.as_raw_fd()) {
        Ok(true) => {
            state.jobs[idx].timestamp_file = Some(file);
            true
        }
        Ok(false) => {
            state.explain(&format!(
                "Job `{}` locked by another anacron - skipping",
                state.jobs[idx].ident
            ));
            false
        }
        Err(e) => state.die(&format!("fcntl() error for {}: {e}", state.jobs[idx].ident)),
    }
}

fn arrange_jobs(state: &mut State) {
    state.arranged_jobs.clear();
    for idx in 0..state.jobs.len() {
        let arg_num = state.jobs[idx].arg_num;
        if arg_num == -1 {
            continue;
        }
        if state.opts.update_only || state.opts.testing_only || consider_job(state, idx) {
            state.arranged_jobs.push(idx);
        }
    }

    state.arranged_jobs.sort_by(|a, b| {
        let ja = &state.jobs[*a];
        let jb = &state.jobs[*b];
        if state.opts.now {
            let d = ja.arg_num - jb.arg_num;
            if d != 0 {
                return if d < 0 {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
        }
        let d = ja.delay - jb.delay;
        if d != 0 {
            return if d < 0 {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let d2 = ja.tab_line - jb.tab_line;
        if d2 < 0 {
            Ordering::Less
        } else if d2 > 0 {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
}

fn update_timestamp(state: &mut State, idx: usize) {
    let ident = state.jobs[idx].ident.clone();
    let stamp = format!(
        "{:04}{:02}{:02}\n",
        state.year, state.month, state.day_of_month
    );
    let file = match state.jobs[idx].timestamp_file.as_mut() {
        Some(file) => file,
        None => state.die(&format!("missing timestamp lock for {ident}")),
    };
    if let Err(e) = file.seek(SeekFrom::Start(0)) {
        state.die(&format!("Can't lseek timestamp file for job {ident}: {e}"));
    }
    if let Err(e) = file.write_all(stamp.as_bytes()) {
        state.die(&format!("Can't write timestamp file for job {ident}: {e}"));
    }
    if let Err(e) = file.set_len(9) {
        state.die(&format!("ftruncate error for {ident}: {e}"));
    }
}

fn fake_job(state: &mut State, idx: usize) {
    let ident = state.jobs[idx].ident.clone();
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&ident)
        .unwrap_or_else(|e| {
            state.die(&format!("Can't open timestamp file for job {}: {e}", ident))
        });
    state.jobs[idx].timestamp_file = Some(f);
    update_timestamp(state, idx);
    state.jobs[idx].timestamp_file = None;
}

fn time_till(state: &State, idx: usize) -> u64 {
    if state.opts.now {
        return 0;
    }
    let tn = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let tj = state.start_sec + i64::from(state.jobs[idx].delay) * 60;
    if tj < tn {
        return 0;
    }
    let delta = tj - tn;
    if delta > 3600 * 24 {
        return 0;
    }
    delta as u64
}

fn apply_job_env(state: &State, idx: usize, cmd: &mut Command) {
    if let Some(last_idx) = state.jobs[idx].prev_env_idx {
        for er in state.envs.iter().take(last_idx + 1) {
            if let Some((name, value)) = er.assign.split_once('=') {
                cmd.env(name, value);
            }
        }
    }
}

fn launch_job(state: &mut State, idx: usize) {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(&state.jobs[idx].command);
    apply_job_env(state, idx, &mut cmd);
    cmd.current_dir("/");

    if state.in_background {
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::null());
    }

    // SAFETY: called in child process before exec.
    unsafe {
        cmd.pre_exec(|| {
            let _ = nix::sys::signal::signal(
                nix::sys::signal::Signal::SIGUSR1,
                nix::sys::signal::SigHandler::SigDfl,
            );
            Ok(())
        });
    }

    let child = cmd.spawn().unwrap_or_else(|e| {
        state.die(&format!(
            "failed to spawn job `{}`: {e}",
            state.jobs[idx].ident
        ))
    });
    state.explain(&format!("Job `{}` started", state.jobs[idx].ident));
    state.jobs[idx].job_child = Some(child);
}

fn tend_job(state: &mut State, idx: usize, status: ExitStatus) {
    update_timestamp(state, idx);
    state.jobs[idx].timestamp_file = None;

    if status.success() {
        state.explain(&format!("Job `{}` terminated", state.jobs[idx].ident));
    } else if let Some(code) = status.code() {
        state.explain(&format!(
            "Job `{}` terminated (exit status: {code})",
            state.jobs[idx].ident
        ));
    } else {
        state.complain(&format!(
            "Job `{}` terminated abnormally",
            state.jobs[idx].ident
        ));
    }
}

fn reap_children(state: &mut State) {
    let indices = state.arranged_jobs.clone();
    for idx in indices {
        if let Some(child) = state.jobs[idx].job_child.as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                state.jobs[idx].job_child = None;
                tend_job(state, idx, status);
            }
        }
    }
}

fn wait_jobs(state: &mut State) {
    loop {
        reap_children(state);
        if state
            .arranged_jobs
            .iter()
            .all(|idx| state.jobs[*idx].job_child.is_none())
        {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn main() {
    let args: Vec<OsString> = env::args_os().collect();
    let argv0 = args
        .first()
        .and_then(|a| a.to_str())
        .unwrap_or("anacron")
        .to_string();
    let program_name = Path::new(&argv0)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("anacron")
        .to_string();

    let opts = match parse_opts(args, &program_name) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("type: `{program_name} -h` for more information");
            process::exit(FAILURE_EXIT);
        }
    };

    let now = Local::now();
    let start_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let day_now = day_num(now.year(), now.month() as i32, now.day() as i32).unwrap_or_else(|| {
        eprintln!("Invalid date (this is really embarrassing)");
        process::exit(FAILURE_EXIT);
    });

    let mut state = State {
        opts,
        program_name,
        in_background: false,
        complaints: 0,
        start_sec,
        year: now.year(),
        month: now.month() as i32,
        day_of_month: now.day() as i32,
        day_now,
        range_start: -1,
        range_stop: -1,
        preferred_hour: -1,
        random_delay: 0,
        envs: Vec::new(),
        jobs: Vec::new(),
        arranged_jobs: Vec::new(),
    };

    let original_cwd = env::current_dir()
        .unwrap_or_else(|e| state.die(&format!("Can't save current directory: {e}")));

    if let Err(e) = env::set_current_dir(&state.opts.spooldir) {
        state.die(&format!("Can't chdir to {}: {e}", state.opts.spooldir));
    }

    if !state.opts.no_daemon && !state.opts.testing_only {
        daemon(true, false).unwrap_or_else(|e| state.die(&format!("failed to daemonize: {e}")));
        state.in_background = true;
    }

    if !state.opts.update_only && !state.opts.testing_only {
        state.explain(&format!(
            "Anacron started on {:04}-{:02}-{:02}",
            state.year, state.month, state.day_of_month
        ));
    }

    read_tab(&mut state, &original_cwd);
    arrange_jobs(&mut state);

    if state.opts.testing_only {
        process::exit(if state.complaints > 0 { 1 } else { 0 });
    }

    if state.opts.update_only {
        let jobs = state.arranged_jobs.clone();
        for idx in jobs {
            fake_job(&mut state, idx);
            state.explain(&format!(
                "Updated timestamp for job `{}` to {:04}-{:02}-{:02}",
                state.jobs[idx].ident, state.year, state.month, state.day_of_month
            ));
        }
        process::exit(0);
    }

    for idx in &state.arranged_jobs {
        if state.opts.now {
            state.explain(&format!("Will run job `{}`", state.jobs[*idx].ident));
        } else {
            state.explain(&format!(
                "Will run job `{}` in {} min.",
                state.jobs[*idx].ident, state.jobs[*idx].delay
            ));
        }
    }
    if state.opts.serialize && !state.arranged_jobs.is_empty() {
        state.explain("Jobs will be executed sequentially");
    }

    let jobs = state.arranged_jobs.clone();
    for idx in jobs {
        let wait_s = time_till(&state, idx);
        if wait_s > 0 {
            let mut left = wait_s;
            while left > 0 {
                reap_children(&mut state);
                let sl = left.min(1);
                thread::sleep(Duration::from_secs(sl));
                left -= sl;
            }
        }
        if state.opts.serialize {
            wait_jobs(&mut state);
        }
        launch_job(&mut state, idx);
    }

    wait_jobs(&mut state);
    let n = state.arranged_jobs.len();
    state.explain(&format!(
        "Normal exit ({n} job{} run)",
        if n == 1 { "" } else { "s" }
    ));
}
