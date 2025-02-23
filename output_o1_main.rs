// main.rs (example "anacron-rs")

use chrono::{Datelike, Local, TimeZone};
use nix::errno::Errno;
use nix::libc::{pid_t, uid_t, gid_t};
use nix::sys::signal;
use nix::unistd::{fork, ForkResult, getuid, getgid, close as nix_close, dup2};
use regex::Regex;
use std::collections::VecDeque;
use std::env;
use std::ffi::{CString, OsString};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Read, Write, Seek, SeekFrom};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, MetadataExt};
use std::path::Path;
use std::process::exit;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{cmp, mem, ptr, str};
use std::time::{SystemTime, UNIX_EPOCH};

// --------------------------------------------------------------------
// Constants and global-like definitions, mimicking the C #defines
// --------------------------------------------------------------------

const FAILURE_EXIT: i32 = 1;
const MAX_MSG: usize = 150;

/// Equivalent of the "named periods"
///   1 -> monthly
///   2 -> yearly
///   3 -> daily
///   4 -> weekly
#[derive(Debug, Clone, Copy, PartialEq)]
enum NamedPeriod {
    Monthly = 1,
    Yearly = 2,
    Daily = 3,
    Weekly = 4,
    Unknown = 255,
}

/// If you want advanced syslog integration, you could tie in with the `syslog` crate.
/// Here we just do simple printing.
fn explain(msg: &str) {
    eprintln!("[INFO] {}", msg);
}

fn complain(msg: &str) {
    eprintln!("[ERROR] {}", msg);
}

fn die(msg: &str) -> ! {
    eprintln!("[FATAL] {}", msg);
    exit(FAILURE_EXIT);
}

// --------------------------------------------------------------------
// Data structures
// --------------------------------------------------------------------

/// Represents one environment assignment `VAR=VALUE` from anacrontab
#[derive(Debug)]
struct EnvRec {
    assign: String,
}

/// Represents one job line from anacrontab
#[derive(Debug)]
struct JobRec {
    period: i32,              // e.g. 7, 30, etc.
    named_period: NamedPeriod,
    delay: i32,               // in minutes
    ident: String,            // "daily", "testjob", etc.
    command: String,          // shell command
    mailto: Option<String>,
    no_mail_output: bool,

    // Original line info
    tab_line: i32,
    arg_num: i32,

    // For runtime / child mgmt:
    timestamp_fd: Option<RawFd>,
    input_fd: Option<RawFd>,
    output_fd: Option<RawFd>,
    mail_header_size: u64,
    job_pid: Option<pid_t>,
    mailer_pid: Option<pid_t>,
    drop_job: bool,

    // last env record pointer (in C version). We'll store index or pointer in Rust.
    prev_env_index: Option<usize>,
}

/// The "global" configuration / program state
#[derive(Debug)]
struct ProgramState {
    primary_pid: pid_t,
    program_name: String,
    anacrontab: String,
    spooldir: String,

    // Command-line boolean flags
    serialize: bool,
    force: bool,
    update_only: bool,
    now: bool,
    no_daemon: bool,
    quiet: bool,
    testing_only: bool,

    // "day_now" is the day number according to day_num() at startup
    day_now: i32,
    year: i32,
    month: i32,
    day_of_month: i32,

    // Are we in background
    in_background: bool,

    // The environment records
    env_recs: Vec<EnvRec>,
    // The jobs read from anacrontab
    job_recs: Vec<JobRec>,

    // After we decide which jobs to run, we store them in an array
    job_array: Vec<usize>, // indices into job_recs
    njobs: usize,

    // number of running job children, number of running mailers
    running_jobs: usize,
    running_mailers: usize,

    // Some counters
    complaints: usize,

    start_sec: i64, // seconds since epoch when started

    range_start: i32,
    range_stop: i32,
    preferred_hour: i32,

    job_args: Vec<String>,

    // random added delay
    random_number: i32,
}

// We'll store an Arc<Mutex<ProgramState>> so that signal handlers can mutate it
// in a controlled manner. This is a single-threaded example, so usage is simpler.
lazy_static::lazy_static! {
    static ref GLOBAL_STATE: Arc<Mutex<ProgramState>> = Arc::new(Mutex::new(
        ProgramState {
            primary_pid: 0,
            program_name: "".to_owned(),
            anacrontab: "".to_owned(),
            spooldir: "".to_owned(),
            serialize: false,
            force: false,
            update_only: false,
            now: false,
            no_daemon: false,
            quiet: false,
            testing_only: false,
            day_now: 0,
            year: 0,
            month: 0,
            day_of_month: 0,
            in_background: false,
            env_recs: vec![],
            job_recs: vec![],
            job_array: vec![],
            njobs: 0,
            running_jobs: 0,
            running_mailers: 0,
            complaints: 0,
            start_sec: 0,
            range_start: -1,
            range_stop: -1,
            preferred_hour: -1,
            job_args: vec![],
            random_number: 0,
        }
    ));
}

// --------------------------------------------------------------------
// "gregor.c" logic: day_num, leap year, etc.
// --------------------------------------------------------------------

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0) && ((year % 100 != 0) || (year % 400 == 0))
}

/// Return day number since 1 AD in "proleptic Gregorian calendar".
/// Return -1 if invalid or out-of-range.
fn day_num(year: i32, month: i32, day: i32) -> i32 {
    if year < 1 || month < 1 || month > 12 || day < 1 {
        return -1;
    }
    // Rough overflow check
    if year > (i32::MAX / 366) {
        return -1;
    }
    // Check day vs days in month
    let mut days_in_month = [31,28,31,30,31,30,31,31,30,31,30,31];
    if is_leap_year(year) {
        days_in_month[1] = 29;
    }
    if day as usize > days_in_month[(month - 1) as usize] {
        return -1;
    }

    // # of days up to last year
    // year-1 full years
    let y_minus_1 = year - 1;
    let dn = (y_minus_1 * 365)
           + (y_minus_1 / 4)
           - (y_minus_1 / 100)
           + (y_minus_1 / 400);

    // days so far in current year
    let mut sum = dn;
    for m in 0..(month-1) {
        sum += days_in_month[m as usize];
    }
    sum + day
}

// --------------------------------------------------------------------
// Simple logger translations
// For more advanced logging or syslog, see the `syslog` or `log` crates.
// --------------------------------------------------------------------

fn complain_incr(msg: &str) {
    let mut st = GLOBAL_STATE.lock().unwrap();
    st.complaints += 1;
    complain(msg);
}

// --------------------------------------------------------------------
// parse_opts / command-line argument logic (from main.c)
// --------------------------------------------------------------------

fn parse_opts_and_args(args: &[String]) {
    let mut st = GLOBAL_STATE.lock().unwrap();

    // (Simplified) usage: anacron-rs [options] [job ...]
    let mut idx = 1;
    while idx < args.len() {
        if !args[idx].starts_with('-') {
            // Rest are job args
            break;
        }
        match args[idx].as_str() {
            "-s" => st.serialize = true,
            "-f" => st.force = true,
            "-u" => st.update_only = true,
            "-n" => {
                st.now = true;
                st.serialize = true;
            },
            "-d" => st.no_daemon = true,
            "-q" => st.quiet = true,
            "-T" => st.testing_only = true,
            "-V" => {
                println!("Anacron-rs demo version 0.1.0");
                std::process::exit(0);
            },
            "-h" => {
                println!("Usage: anacron-rs [options] [jobs...]");
                println!(" -s  Serialize job execution");
                println!(" -f  Force execution");
                println!(" -n  Zero delay, implies -s");
                println!(" -u  Update timestamps only (no job run)");
                println!(" -d  Do not daemonize");
                println!(" -q  Quiet mode");
                println!(" -t <file> Use alternative anacrontab");
                println!(" -T  Test anacrontab (dry parse)");
                println!(" -V  Version");
                println!(" -h  Help");
                std::process::exit(0);
            },
            "-t" => {
                // next arg must be file
                idx += 1;
                if idx >= args.len() {
                    die("Missing file after -t");
                }
                st.anacrontab = args[idx].clone();
            },
            "-S" => {
                // spooldir
                idx += 1;
                if idx >= args.len() {
                    die("Missing spool directory after -S");
                }
                st.spooldir = args[idx].clone();
            },
            other => {
                eprintln!("Invalid option: {}", other);
                std::process::exit(FAILURE_EXIT);
            }
        }
        idx += 1;
    }

    if idx >= args.len() {
        // No specific job arguments: use ["*"]
        st.job_args.push("*".to_owned());
    } else {
        // store the job args
        for j in &args[idx..] {
            st.job_args.push(j.clone());
        }
    }
}

// --------------------------------------------------------------------
// "readtab.c" logic: reading anacrontab
// We do not replicate obstack usage; we store environment records and jobs in vectors.
// --------------------------------------------------------------------

fn read_anacrontab_file() {
    let mut st = GLOBAL_STATE.lock().unwrap();
    if st.anacrontab.is_empty() {
        // default
        // in the original code: ANACRONTAB from anacron-paths.h
        st.anacrontab = "/etc/anacrontab".to_owned();
    }
    if st.spooldir.is_empty() {
        // default
        st.spooldir = "/var/spool/anacron".to_owned();
    }

    let file = match File::open(&st.anacrontab) {
        Ok(f) => f,
        Err(e) => {
            die(&format!("Error opening {}: {}", st.anacrontab, e));
        }
    };
    let mut reader = BufReader::new(file);

    let mut line_num = 0;
    let re_env = Regex::new(r"^[ \t]*([^ \t=]+)[ \t]*=(.*)$").unwrap();
    let re_job = Regex::new(r"^[ \t]*([0-9]+)[ \t]+([0-9]+)[ \t]+([^ \t/]+)[ \t]+([^ \t].*)$").unwrap();
    let re_period_job = Regex::new(r"^[ \t]*(@[^ \t]+)[ \t]+([0-9]+)[ \t]+([^ \t/]+)[ \t]+([^ \t].*)$").unwrap();
    let re_blank = Regex::new(r"^[ \t]*(#.*)?$").unwrap();

    while let Some(Ok(line)) = reader.lines().next() {
        let line = line;
        line_num += 1;
        let trim_line = line.trim_end();

        // Check blank or comment
        if re_blank.is_match(trim_line) {
            continue;
        }

        // Check environment assignment
        if let Some(caps) = re_env.captures(trim_line) {
            // e.g.  SOMEVAR=VALUE
            let var_name = caps.get(1).unwrap().as_str();
            let var_val  = caps.get(2).unwrap().as_str();
            if var_name.starts_with("START_HOURS_RANGE") {
                // parse "NN-NN"
                let range_re = Regex::new(r"^(\d+)-(\d+)$").unwrap();
                if let Some(rcaps) = range_re.captures(var_val) {
                    st.range_start = rcaps.get(1).unwrap().as_str().parse().unwrap_or(-1);
                    st.range_stop  = rcaps.get(2).unwrap().as_str().parse().unwrap_or(-1);
                    if st.range_stop < st.range_start {
                        st.range_start = 0;
                        st.range_stop = 0;
                        complain(&format!("Invalid START_HOURS_RANGE on line {}", line_num));
                    }
                } else {
                    complain(&format!("Invalid START_HOURS_RANGE format on line {}", line_num));
                }
            } else if var_name.starts_with("RANDOM_DELAY") {
                // parse an int
                if let Ok(max_rand) = var_val.parse::<i32>() {
                    st.random_number = unbiased_rand(max_rand);
                } else {
                    complain(&format!("Invalid RANDOM_DELAY on line {}", line_num));
                }
            } else if var_name.starts_with("PREFERRED_HOUR") {
                // parse hour
                if let Ok(h) = var_val.parse::<i32>() {
                    if (0..=24).contains(&h) {
                        st.preferred_hour = h;
                    } else {
                        st.preferred_hour = -1;
                        complain(&format!("Invalid PREFERRED_HOUR on line {}", line_num));
                    }
                } else {
                    complain(&format!("Invalid PREFERRED_HOUR on line {}", line_num));
                }
            }
            // store environment
            let assign = format!("{}={}", var_name, var_val);
            st.env_recs.push(EnvRec { assign });
            continue;
        }

        // Check job
        if let Some(caps) = re_job.captures(trim_line) {
            let period_str  = caps.get(1).unwrap().as_str();
            let delay_str   = caps.get(2).unwrap().as_str();
            let ident       = caps.get(3).unwrap().as_str();
            let command     = caps.get(4).unwrap().as_str();
            let period = match period_str.parse::<i32>() {
                Ok(p) => p,
                Err(_) => {
                    complain(&format!("Invalid period on line {}", line_num));
                    continue;
                }
            };
            let mut delay = match delay_str.parse::<i32>() {
                Ok(d) => d,
                Err(_) => {
                    complain(&format!("Invalid delay on line {}", line_num));
                    continue;
                }
            };
            delay += st.random_number;

            let arg_num = match job_arg_num(&st.job_args, ident) {
                Some(a) => a as i32,
                None => -1
            };
            let jr = JobRec {
                period,
                named_period: NamedPeriod::Unknown,
                delay,
                ident: ident.to_string(),
                command: command.to_string(),
                mailto: None,
                no_mail_output: false,
                tab_line: line_num,
                arg_num,
                timestamp_fd: None,
                input_fd: None,
                output_fd: None,
                mail_header_size: 0,
                job_pid: None,
                mailer_pid: None,
                drop_job: false,
                prev_env_index: if st.env_recs.is_empty() { None } else { Some(st.env_recs.len()-1) },
            };
            st.job_recs.push(jr);
            continue;
        }

        // Check "named period" job:  @monthly, @yearly, @daily, etc.
        if let Some(caps) = re_period_job.captures(trim_line) {
            let period_tag = caps.get(1).unwrap().as_str();  // e.g. "@monthly"
            let delay_str  = caps.get(2).unwrap().as_str();
            let ident      = caps.get(3).unwrap().as_str();
            let command    = caps.get(4).unwrap().as_str();
            let mut named = NamedPeriod::Unknown;
            if period_tag.starts_with("@monthly") {
                named = NamedPeriod::Monthly;
            } else if period_tag.starts_with("@yearly") || period_tag.starts_with("@annually") ||
                      period_tag.starts_with("@annualy") {
                named = NamedPeriod::Yearly;
            } else if period_tag.starts_with("@daily") {
                named = NamedPeriod::Daily;
            } else if period_tag.starts_with("@weekly") {
                named = NamedPeriod::Weekly;
            } else {
                complain(&format!("Unknown named period {} on line {}", period_tag, line_num));
                continue;
            }
            let mut delay = match delay_str.parse::<i32>() {
                Ok(d) => d,
                Err(_) => {
                    complain(&format!("Invalid delay on line {}", line_num));
                    continue;
                }
            };
            delay += st.random_number;
            let arg_num = match job_arg_num(&st.job_args, ident) {
                Some(a) => a as i32,
                None => -1
            };
            let jr = JobRec {
                period: 0,
                named_period: named,
                delay,
                ident: ident.to_string(),
                command: command.to_string(),
                mailto: None,
                no_mail_output: false,
                tab_line: line_num,
                arg_num,
                timestamp_fd: None,
                input_fd: None,
                output_fd: None,
                mail_header_size: 0,
                job_pid: None,
                mailer_pid: None,
                drop_job: false,
                prev_env_index: if st.env_recs.is_empty() { None } else { Some(st.env_recs.len()-1) },
            };
            st.job_recs.push(jr);
            continue;
        }

        // If we got here, unknown line
        complain(&format!("Invalid syntax on line {}", line_num));
    }
}

/// Find if the job ident matches one of the job_args.  
/// Return Some(index) if matched, else None.
fn job_arg_num(args: &[String], ident: &str) -> Option<usize> {
    // The original used fnmatch() in C.  
    // We can replicate naive wildcard or do substring matching.  
    // For simplicity, we do an exact match if arg != "*".  
    // Or check if arg == "*"
    // Or you can add more advanced matching (e.g. regex).
    for (i, arg) in args.iter().enumerate() {
        if arg == "*" {
            return Some(i);
        }
        if arg == ident {
            return Some(i);
        }
    }
    None
}

// A utility to produce an unbiased random in [0..max].
fn unbiased_rand(max: i32) -> i32 {
    if max <= 0 {
        return 0;
    }
    let r = rand::random::<u32>();
    // This is just a naive approach.  For a truly unbiased approach, do a loop as in the C code, or use distributions from `rand` crate.
    (r % (max as u32)) as i32
}

// --------------------------------------------------------------------
// Sorting & arrangement
// The final job list st.job_array is sorted by (arg_num, then delay, then line).
// --------------------------------------------------------------------

fn arrange_jobs() {
    let mut st = GLOBAL_STATE.lock().unwrap();
    // Collect the indices of jobs that we will consider launching
    let mut array = Vec::new();
    for (i, jr) in st.job_recs.iter().enumerate() {
        // if job has arg_num != -1 => we run it, or if "force" => ... (C code had consider_job)
        // But we replicate the "consider_job" logic for skipping if the time hasn't come,
        // or if locked by another.  For brevity, we skip the fcntl lock check here and rely on "force".
        // If you want to replicate the entire "lock.c" logic, see next section. 
        if jr.arg_num != -1 || st.force || st.update_only || st.testing_only {
            // We'll do the real lock check in `consider_job()`.  
            // We'll do it after we build the array.  
            array.push(i);
        }
    }
    // Now we sort
    array.sort_by(|&a, &b| {
        let ja = &st.job_recs[a];
        let jb = &st.job_recs[b];
        // first compare arg_num if `st.now`, else skip
        if st.now {
            let d = ja.arg_num.cmp(&jb.arg_num);
            if d != std::cmp::Ordering::Equal {
                return d;
            }
        }
        // next compare delay
        let d2 = ja.delay.cmp(&jb.delay);
        if d2 != std::cmp::Ordering::Equal {
            return d2;
        }
        // next compare line number
        ja.tab_line.cmp(&jb.tab_line)
    });
    st.njobs = array.len();
    st.job_array = array;
}

// --------------------------------------------------------------------
// "lock.c" logic: opening a timestamp file, exclusive fcntl lock, etc.
// For brevity, we show a smaller portion. We use the `nix` crate for fcntl locks.
// --------------------------------------------------------------------

use nix::fcntl::{FcntlArg, FlockArg, OFlag, flock, locktype, fcntl};

fn open_timestamp_file(jr: &mut JobRec) -> std::io::Result<()> {
    // O_RDWR | O_CREAT, mode 0600
    let fd = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .open(&jr.ident)?;
    let raw = fd.as_raw_fd();
    // set close-on-exec
    // Typically done by FD_CLOEXEC:
    nix::fcntl::fcntl(raw, FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC))
        .map_err(|e| std::io::Error::from_raw_os_error(e as i32))?;

    // fchown to our euid/egid
    let uid: uid_t = getuid().as_raw();
    let gid: gid_t = getgid().as_raw();
    nix::unistd::fchown(raw, Some(uid), Some(gid))
        .map_err(|e| std::io::Error::from_raw_os_error(e as i32))?;
    // done by .mode(0o600) => same as fchmod
    jr.timestamp_fd = Some(raw);
    // We must not drop fd at the end:
    mem::forget(fd);
    Ok(())
}

/// Attempt an exclusive (non-blocking) lock on the timestamp file
fn lock_file(fd: RawFd) -> bool {
    match flock(fd, locktype::LockExclusive, false) {
        Ok(_) => true,
        Err(e) => {
            if e == Errno::EACCES || e == Errno::EAGAIN {
                false
            } else {
                die(&format!("fcntl() error: {}", e));
            }
        }
    }
}

/// Release the lock and close the file
fn unlock(jr: &mut JobRec) {
    if let Some(fd) = jr.timestamp_fd {
        // in C code, we just close.  Releasing the lock in an fcntl world is done on close.
        let _ = nix_close(fd);
        jr.timestamp_fd = None;
    }
}

/// Read the existing timestamp "YYYYMMDD" from the file
fn read_timestamp(fd: RawFd) -> Option<(i32, i32, i32)> {
    let mut file = unsafe { File::from_raw_fd(fd) };
    let mut buf = [0u8; 8];
    let n = file.read(&mut buf).ok()?;
    // We re-acquire the fd so we don't close it:
    let _ = file.seek(SeekFrom::Start(0)).ok();
    let raw_fd = file.as_raw_fd();
    mem::forget(file);
    if n < 8 {
        return None;
    }
    let s = match std::str::from_utf8(&buf) {
        Ok(ss) => ss,
        Err(_) => return None,
    };
    if let Ok(d) = sscanf_date(s) {
        Some(d)
    } else {
        None
    }
}

/// Helper: parse "YYYYMMDD" into (year,month,day)
fn sscanf_date(s: &str) -> Result<(i32, i32, i32), ()> {
    if s.len() != 8 {
        return Err(());
    }
    let y = s[0..4].parse::<i32>().map_err(|_|())?;
    let m = s[4..6].parse::<i32>().map_err(|_|())?;
    let d = s[6..8].parse::<i32>().map_err(|_|())?;
    Ok((y,m,d))
}

/// Write the date (the day the program started) to the job's timestamp file
fn update_timestamp(jr: &mut JobRec, st: &ProgramState) {
    if let Some(fd) = jr.timestamp_fd {
        let mut file = unsafe { File::from_raw_fd(fd) };
        let date_str = format!("{:04}{:02}{:02}\n", st.year, st.month, st.day_of_month);
        // Seek to start
        file.seek(SeekFrom::Start(0)).expect("lseek error");
        file.write_all(date_str.as_bytes()).expect("write error");
        // Truncate to 9 bytes
        file.set_len(9).expect("ftruncate error");
        let raw_fd = file.as_raw_fd();
        mem::forget(file);
        // done
    }
}

/// "consider_job" from the C code: check if job's time has come, attempt to lock, etc.
/// For brevity, we skip named_period logic checks, but you can add them similarly.
fn consider_job(idx: usize) -> bool {
    let mut st = GLOBAL_STATE.lock().unwrap();
    let jr = &mut st.job_recs[idx];

    // open ts file
    if let Err(e) = open_timestamp_file(jr) {
        die(&format!("Can't open timestamp file for job {}: {}", jr.ident, e));
    }
    let fd = jr.timestamp_fd.unwrap();
    // read current stamp
    if !st.force {
        if let Some((tsy, tsm, tsd)) = read_timestamp(fd) {
            let old_dn = day_num(tsy, tsm, tsd);
            let now_dn = st.day_now;
            if old_dn >= 0 {
                let day_delta = now_dn - old_dn;
                // if day_delta < jr->period => skip
                // or if named_period => do checks
                if jr.named_period == NamedPeriod::Unknown {
                    if day_delta >= 0 && day_delta < jr.period {
                        // skip job
                        unlock(jr);
                        return false;
                    }
                } else {
                    // do named period checks
                    // simplified for brevity:
                    let needed = match jr.named_period {
                        NamedPeriod::Monthly => 30,
                        NamedPeriod::Yearly  => 365,
                        NamedPeriod::Daily   => 1,
                        NamedPeriod::Weekly  => 7,
                        _ => 0,
                    };
                    if day_delta >= 0 && day_delta < needed {
                        unlock(jr);
                        return false;
                    }
                }
            }
        }
    }
    // try lock
    if lock_file(fd) {
        true
    } else {
        unlock(jr);
        explain(&format!("Job `{}` locked by another anacron - skipping", jr.ident));
        false
    }
}

// --------------------------------------------------------------------
// "runjob.c" logic: launching the job, capturing output, mailing results, etc.
// We omit full emailing example; you can run "sendmail" via std::process::Command.
// --------------------------------------------------------------------

fn launch_job(idx: usize) {
    let mut st = GLOBAL_STATE.lock().unwrap();
    let jr_ptr = &mut st.job_recs[idx];
    explain(&format!("Launching job `{}`", jr_ptr.ident));

    // Possibly set up temp file for capturing output, if not no_mail_output
    let no_mail_output = env::var("NO_MAIL_OUTPUT").unwrap_or_default();
    jr_ptr.no_mail_output = !no_mail_output.is_empty();

    if !jr_ptr.no_mail_output {
        // create a temporary file
        let (fdin, fdout) = make_temp_files().unwrap();
        jr_ptr.input_fd = Some(fdin);
        jr_ptr.output_fd = Some(fdout);

        // Write some mail headers if desired...
        let mut out = unsafe { File::from_raw_fd(fdout) };
        writeln!(out, "From: Anacron <anacron@localhost>").ok();
        writeln!(out, "To: ???").ok();
        writeln!(out, "Subject: Anacron job '{}' output", jr_ptr.ident).ok();
        writeln!(out, "").ok();
        jr_ptr.mail_header_size = out.metadata().unwrap().len();
        let raw_fd = out.as_raw_fd();
        mem::forget(out);
    }

    let command = jr_ptr.command.clone();
    jr_ptr.job_pid = Some(do_fork_exec(command, jr_ptr.output_fd, jr_ptr.no_mail_output));
    st.running_jobs += 1;
}

fn make_temp_files() -> std::io::Result<(RawFd, RawFd)> {
    // We create a named temp file then open it for read and write separately, then unlink.
    // In Rust, easiest might be NamedTempFile, but we want separate fds. We'll do manual approach:
    let dir = env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    let mut tmpl = format!("{}/anacronXXXXXX", dir);
    let mut bytes = tmpl.into_bytes();
    // we call libc::mkstemp on that buffer
    let fd_out = unsafe { libc::mkstemp(bytes.as_mut_ptr() as *mut i8) };
    if fd_out < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // we have the filename
    let cstr = CString::new(bytes.split(|&c| c == 0).next().unwrap()).unwrap();
    // open read side
    let fd_in = unsafe {
        libc::open(
            cstr.as_ptr(),
            libc::O_RDONLY,
        )
    };
    if fd_in < 0 {
        let _ = unsafe { libc::close(fd_out) };
        return Err(std::io::Error::last_os_error());
    }
    // unlink
    let _ = unsafe { libc::unlink(cstr.as_ptr()) };

    // set close-on-exec
    nix::fcntl::fcntl(fd_out, FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC))?;
    nix::fcntl::fcntl(fd_in, FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC))?;

    Ok((fd_in, fd_out))
}

/// Return child's pid
fn do_fork_exec(command: String, output_fd: Option<RawFd>, no_mail_output: bool) -> pid_t {
    match unsafe{fork()} {
        Ok(ForkResult::Child) => {
            // In child
            if !no_mail_output {
                // redirect stdout, stderr to output_fd
                if let Some(fd) = output_fd {
                    // close stdout,stderr
                    let _ = nix_close(1);
                    let _ = nix_close(2);
                    // dup2
                    if let Err(e) = dup2(fd, 1) {
                        die(&format!("dup2 stdout error: {}", e));
                    }
                    if let Err(e) = dup2(fd, 2) {
                        die(&format!("dup2 stderr error: {}", e));
                    }
                }
            }
            // reset signal mask, etc.  Then exec
            let shell = "/bin/sh";
            let args = ["-c", &command];
            // We can use std::process::Command, but for demonstration let's do a raw exec:
            unsafe {
                let c_shell = CString::new(shell).unwrap();
                let c_arg0 = CString::new(shell).unwrap();
                let c_arg1 = CString::new("-c").unwrap();
                let c_cmd  = CString::new(command).unwrap();
                let argv: [*const i8; 4] = [
                    c_arg0.as_ptr(),
                    c_arg1.as_ptr(),
                    c_cmd.as_ptr(),
                    ptr::null()
                ];
                libc::execvp(c_shell.as_ptr(), argv.as_ptr());
                // If exec fails
                let err_no = *libc::__errno_location();
                die(&format!("exec /bin/sh -c '{}' failed: {}", command, err_no));
            }
        },
        Ok(ForkResult::Parent { child }) => {
            let pid = child.as_raw();
            pid
        },
        Err(e) => {
            die(&format!("Fork failed: {}", e));
        }
    }
}

// "tend_children": wait on child processes, figure out if job or mailer, etc.
// For simplicity, we poll.  In real code, we'd set up a signal handler.  
// Or call waitpid in a loop after receiving SIGCHLD.

fn wait_for_children() {
    let mut st = GLOBAL_STATE.lock().unwrap();
    while st.running_jobs > 0 || st.running_mailers > 0 {
        drop(st);
        // Attempt a blocking wait
        let mut status: i32 = 0;
        let wp = unsafe { libc::waitpid(-1, &mut status, 0) };
        if wp < 0 {
            // Possibly ECHILD => no children
        }
        st = GLOBAL_STATE.lock().unwrap();
        if wp > 0 {
            // figure out which job or mailer
            for idx in 0..st.job_recs.len() {
                if Some(wp) == st.job_recs[idx].job_pid {
                    // job done
                    tend_job(idx, status);
                    break;
                }
                if Some(wp) == st.job_recs[idx].mailer_pid {
                    tend_mailer(idx, status);
                    break;
                }
            }
        }
    }
}

fn tend_job(idx: usize, status: i32) {
    let mut st = GLOBAL_STATE.lock().unwrap();
    let jr = &mut st.job_recs[idx];
    update_timestamp(jr, &st);
    unlock(jr);

    let code = if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else if libc::WIFSIGNALED(status) {
        let sig = libc::WTERMSIG(status);
        eprintln!("Job `{}` killed by signal {}", jr.ident, sig);
        1
    } else {
        1
    };
    if code == 0 {
        explain(&format!("Job `{}` terminated", jr.ident));
    } else {
        explain(&format!("Job `{}` terminated with status {}", jr.ident, code));
    }
    jr.job_pid = None;
    st.running_jobs -= 1;

    // if it produced output => mail. For brevity, we do not implement "launch_mailer".
    // If you do, you'd store mailer_pid, increment st.running_mailers, etc.
    if !jr.no_mail_output {
        let out_sz = file_size(jr.output_fd.unwrap());
        if out_sz > jr.mail_header_size {
            // do mail
            // ...
        }
        // close fds
        let _ = nix_close(jr.output_fd.unwrap());
        let _ = nix_close(jr.input_fd.unwrap());
        jr.output_fd = None;
        jr.input_fd = None;
    }
}

fn file_size(fd: RawFd) -> u64 {
    let mut f = unsafe { File::from_raw_fd(fd) };
    let sz = f.metadata().map(|m| m.len()).unwrap_or(0);
    let raw_fd = f.as_raw_fd();
    mem::forget(f);
    sz
}

fn tend_mailer(idx: usize, status: i32) {
    let mut st = GLOBAL_STATE.lock().unwrap();
    let jr = &mut st.job_recs[idx];
    if libc::WIFEXITED(status) {
        let code = libc::WEXITSTATUS(status);
        if code != 0 {
            complain_incr(&format!("Mailer for job `{}` exited with {}", jr.ident, code));
        }
    } else if libc::WIFSIGNALED(status) {
        let sig = libc::WTERMSIG(status);
        complain_incr(&format!("Mailer for job `{}` got signal {}", jr.ident, sig));
    }
    jr.mailer_pid = None;
    st.running_mailers -= 1;
}

// --------------------------------------------------------------------
// The main() entry
// --------------------------------------------------------------------

fn main() {
    let mut st = GLOBAL_STATE.lock().unwrap();
    st.program_name = Path::new(&env::args().next().unwrap())
        .file_name().unwrap()
        .to_string_lossy().into_owned();
    drop(st);

    let args: Vec<String> = env::args().collect();
    parse_opts_and_args(&args);

    // Possibly chdir to spooldir if needed
    // Possibly do "daemonize" if needed, etc.

    // Record start time
    {
        let now = Local::now();
        let mut st = GLOBAL_STATE.lock().unwrap();
        st.start_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH).unwrap()
            .as_secs() as i64;
        st.year = now.year();
        st.month = now.month() as i32;
        st.day_of_month = now.day() as i32;
        st.day_now = day_num(st.year, st.month, st.day_of_month);
        if st.day_now < 0 {
            die("Invalid date?!");
        }
        explain(&format!("Anacron started on {:04}-{:02}-{:02}", st.year, st.month, st.day_of_month));
    }

    // read tab
    read_anacrontab_file();

    let mut st = GLOBAL_STATE.lock().unwrap();
    if st.testing_only {
        if st.complaints > 0 {
            exit(1);
        } else {
            exit(0);
        }
    }
    if st.update_only {
        // "fake_jobs" => just update timestamps
        for i in 0..st.job_recs.len() {
            if st.job_recs[i].arg_num != -1 {
                // open + lock + update timestamp
                drop(st);
                if consider_job(i) {
                    let mut st2 = GLOBAL_STATE.lock().unwrap();
                    let jr = &mut st2.job_recs[i];
                    update_timestamp(jr, &st2);
                    unlock(jr);
                    explain(&format!("Updated timestamp for job `{}`", jr.ident));
                }
                st = GLOBAL_STATE.lock().unwrap();
            }
        }
        exit(0);
    }

    // finalize job arrangement
    drop(st);
    arrange_jobs();

    // Actually run jobs
    let mut st = GLOBAL_STATE.lock().unwrap();
    for &idx in &st.job_array {
        drop(st);
        if !consider_job(idx) {
            st = GLOBAL_STATE.lock().unwrap();
            continue;
        }
        let wait_secs = time_till(&GLOBAL_STATE, idx);
        drop(st);
        if wait_secs > 0 {
            std::thread::sleep(std::time::Duration::from_secs(wait_secs as u64));
        }
        if st.serialize {
            // wait for existing to finish
            wait_for_running_jobs();
        }
        launch_job(idx);
        st = GLOBAL_STATE.lock().unwrap();
    }
    drop(st);

    // Wait for all children
    wait_for_children();
    explain("Normal exit");
}

fn time_till(gs: &Arc<Mutex<ProgramState>>, idx: usize) -> i64 {
    let st = gs.lock().unwrap();
    let jr = &st.job_recs[idx];
    if st.now {
        return 0;
    }
    let now_sec = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    let run_sec = st.start_sec + (jr.delay as i64) * 60;
    if run_sec < now_sec {
        return 0;
    }
    // if run_sec - now_sec > 86400 => ...
    run_sec - now_sec
}

fn wait_for_running_jobs() {
    loop {
        let st = GLOBAL_STATE.lock().unwrap();
        if st.running_jobs == 0 {
            break;
        }
        drop(st);
        // wait on at least one child
        let mut status = 0;
        let wp = unsafe { libc::waitpid(-1, &mut status, 0) };
        if wp < 0 {
            break;
        }
        let mut st2 = GLOBAL_STATE.lock().unwrap();
        if wp > 0 {
            for idx in 0..st2.job_recs.len() {
                if Some(wp) == st2.job_recs[idx].job_pid {
                    tend_job(idx, status);
                    break;
                }
                if Some(wp) == st2.job_recs[idx].mailer_pid {
                    tend_mailer(idx, status);
                    break;
                }
            }
        }
    }
}
