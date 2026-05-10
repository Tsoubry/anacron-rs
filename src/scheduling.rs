use std::{
    env,
    ffi::CString,
    mem,
    os::raw::{c_char, c_int},
    process, ptr,
    rc::Rc,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::SystemTime,
};

use chrono::{DateTime, Local, MappedLocalTime, TimeZone as _, Timelike as _};
use libc::{
    SA_NOCLDSTOP, SIG_BLOCK, SIG_SETMASK, SIGALRM, SIGCHLD, SIGUSR1, sigaction, sigaddset, sigdelset, sigemptyset,
    sigprocmask, sigset_t, sigsuspend,
};
use log::{debug, info};
use nix::{
    sys::wait::{WaitPidFlag, WaitStatus, waitpid},
    unistd::{self, ForkResult, Pid, chdir, fork},
};

use crate::{
    cli::CliArgs,
    error::{CriticalError, ProcessResult},
    gregor::{
        day_num, days_last_month, days_last_year, days_this_month, days_this_year, get_current_date, get_current_days,
        get_current_seconds,
    },
    logging::disable_log,
    ops::{lock_file, open_timestamp_file, read_timestamp_file, update_timestamp_file},
    tabfile::{Job, Period, get_environment_variables},
};

// TODO: check if nix can't be used instead of some of the unsafe libc functions
// TODO: in background and log_enabled should probably be merged in 1 signal to enable the logger

static IN_BACKGROUND: AtomicBool = AtomicBool::new(false);
static PRIMARY_PID: AtomicU32 = AtomicU32::new(0); // Safe initial value, anacron will never get this process id.

static GOT_SIGALRM: AtomicBool = AtomicBool::new(false);
static GOT_SIGCHLD: AtomicBool = AtomicBool::new(false);
static GOT_SIGUSR1: AtomicBool = AtomicBool::new(false);

pub fn consider_job(
    job: &Job,
    cli_args: &CliArgs,
    preferred_hour: Option<u32>,
    start_hours: Option<u32>,
    start_hours_end: Option<u32>,
) -> ProcessResult<bool> {
    let fd = open_timestamp_file(cli_args.spooldir, Rc::clone(&job.identifier))?;

    // Is it too early?
    if let Ok(buf) = read_timestamp_file(&fd)
        && !cli_args.force
    {
        let day_number = {
            if let Ok(year_bytes) = buf[0..4].try_into()
                && let Ok(month_bytes) = buf[4..6].try_into()
                && let Ok(day_of_month_bytes) = buf[6..8].try_into()
            {
                day_num(
                    i32::from_le_bytes(year_bytes),
                    i32::from_le_bytes(month_bytes),
                    i32::from_le_bytes(day_of_month_bytes),
                )
            } else {
                0
            }
        };

        let day_delta = get_current_days().saturating_sub(day_number);

        let period_days = match job.period {
            Period::Days(days) => days,
            Period::Daily | Period::Monthly | Period::Weekly | Period::Yearly => 0,
        };

        // if day_delta is negative, we assume there was a clock skew and re-run any affected jobs
        // otherwise we check if the job's time has come
        if day_delta >= 0 && day_delta < (period_days.cast_signed()) {
            // yes, skip job
            return Ok(false);
        }

        // If it's a named period.
        if !matches!(job.period, Period::Days(_)) {
            let period: i32;
            let bypass: i32;

            match job.period {
                Period::Monthly => {
                    period = days_last_month();
                    bypass = days_this_month();
                }
                Period::Yearly => {
                    period = days_last_year();
                    bypass = days_this_year();
                }
                Period::Daily => {
                    period = 1;
                    bypass = 1;
                }
                Period::Weekly => {
                    period = 7;
                    bypass = 7;
                }
                Period::Days(_) => unreachable!(),
            }

            debug!("Checking against {day_delta} with {period}");

            if day_delta < period && day_delta != bypass {
                return Ok(false);
            }
        }

        let jobtime = get_current_seconds().saturating_add(i64::from(job.delay).saturating_mul(60));

        let ts = parse_timestamp(jobtime)?;

        if let Some(pref_hour) = preferred_hour
            && !cli_args.now
            && ts.hour() != pref_hour
        {
            debug!(
                "The job's {} preferred hour {} was missed, skipping the job.",
                &job.identifier, pref_hour
            );

            return Ok(false);
        }

        if let (Some(start), Some(end)) = (start_hours, start_hours_end)
            && !cli_args.now
            && (ts.hour() < start || ts.hour() >= end)
        {
            debug!(
                "The job `{}' falls out of the {:02}:00-{:02}:00 hours range, skipping.",
                &job.identifier, start, end
            );
            return Ok(false);
        }
    }

    // no! try to grab the lock
    if lock_file(fd) {
        Ok(true)
    } else {
        info!("Job `{}' locked by another anacron - skipping", job.identifier);
        Ok(false)
    }
}

pub fn set_in_background(in_bg: bool) {
    IN_BACKGROUND.store(in_bg, Ordering::Relaxed);
}

// TODO: use this function again
// pub fn get_is_in_background() -> bool {
//     IN_BACKGROUND.load(Ordering::Relaxed)
// }

pub fn set_primary_pid() {
    PRIMARY_PID.store(process::id(), Ordering::Relaxed);
}

pub fn get_primary_pid() -> u32 {
    PRIMARY_PID.load(Ordering::Relaxed)
}

#[allow(clippy::needless_pass_by_value, reason = "False positive")]
pub fn fake_job(spooldir: &str, ident: Rc<str>, year: i32, month: u32, day_of_month: u32) -> ProcessResult<()> {
    // no locking needed
    let fd = open_timestamp_file(spooldir, Rc::clone(&ident))?;
    update_timestamp_file(fd, Rc::clone(&ident), year, month, day_of_month)?;
    info!("Updated timestamp for job '{ident}' to {year:04}{month:02}{day_of_month:02}");
    Ok(())
}

pub fn fake_jobs(jobs: Vec<Job>, spooldir: &str, start_seconds: i64) -> ProcessResult<()> {
    for job in jobs {
        let now = parse_timestamp(start_seconds)?;
        let (year, month, day) = get_current_date(&now);
        fake_job(spooldir, job.identifier, year, month, day)?;
    }

    Ok(())
}

pub fn explain_intentions(jobs: &[Job], now: bool, serialize: bool) {
    for job in jobs {
        if now {
            info!("Will run job {}", job.identifier);
        } else {
            info!("Will run job `{}' in {} min.", job.identifier, job.delay);
        }
    }

    if serialize && !jobs.is_empty() {
        info!("Jobs will be executed sequentially");
    }
}

#[allow(
    clippy::undocumented_unsafe_blocks,
    reason = "Using libc for all signal handling with the exact same logic as the original anacron."
)]
pub fn set_signal_handling() -> ProcessResult<()> {
    let mut ss: sigset_t = unsafe { mem::zeroed() };
    let null: *mut sigset_t = ptr::null_mut();

    unsafe {
        check_c_error(sigemptyset(&raw mut ss), CriticalError::SigSet)?;
        check_c_error(sigaddset(&raw mut ss, SIGALRM), CriticalError::SigSet)?;
        check_c_error(sigaddset(&raw mut ss, SIGCHLD), CriticalError::SigSet)?;
        check_c_error(sigaddset(&raw mut ss, SIGUSR1), CriticalError::SigSet)?;
        check_c_error(sigprocmask(SIG_BLOCK, &raw const ss, null), CriticalError::SigProcMask)?;
    }

    setup_sig_handler(SIGALRM, handle_sigalrm as *const () as usize, ss, 0)?;
    setup_sig_handler(SIGCHLD, handle_sigchld as *const () as usize, ss, SA_NOCLDSTOP)?;
    setup_sig_handler(SIGUSR1, handle_sigusr1 as *const () as usize, ss, 0)?;

    Ok(())
}

fn check_c_error(ret: c_int, throw_err: CriticalError) -> ProcessResult<()> {
    if ret == -1 { Err(throw_err) } else { Ok(()) }
}

#[allow(
    clippy::undocumented_unsafe_blocks,
    reason = "Using libc for all signal handling with the exact same logic as the original anacron."
)]
fn wait_signal() -> ProcessResult<()> {
    unsafe {
        let mut ss: sigset_t = mem::zeroed();
        let null: *mut sigset_t = ptr::null_mut();

        check_c_error(sigprocmask(0, null, &raw mut ss), CriticalError::SigProcMask)?;
        check_c_error(sigdelset(&raw mut ss, SIGALRM), CriticalError::SigSet)?;
        check_c_error(sigdelset(&raw mut ss, SIGCHLD), CriticalError::SigSet)?;
        check_c_error(sigdelset(&raw mut ss, SIGUSR1), CriticalError::SigSet)?;
        let _ = sigsuspend(&raw const ss);
    };

    Ok(())
}

unsafe extern "C" fn handle_sigalrm(_unused: c_int) {
    GOT_SIGALRM.store(true, Ordering::Relaxed);
}

unsafe extern "C" fn handle_sigchld(_unused: c_int) {
    GOT_SIGCHLD.store(true, Ordering::Relaxed);
}

unsafe extern "C" fn handle_sigusr1(_unused: c_int) {
    GOT_SIGUSR1.store(true, Ordering::Relaxed);
}

#[allow(
    clippy::undocumented_unsafe_blocks,
    reason = "Using libc for all signal handling with the exact same logic as the original anacron."
)]
fn setup_sig_handler(signum: c_int, sig_handle: usize, sigset: sigset_t, flags: i32) -> ProcessResult<()> {
    let mut new: sigaction = unsafe { mem::zeroed() };
    new.sa_sigaction = sig_handle;
    new.sa_mask = sigset;
    new.sa_flags = flags;

    let old: *mut sigaction = ptr::null_mut();

    unsafe {
        check_c_error(sigaction(signum, &raw const new, old), CriticalError::SigAction)?;
    }

    Ok(())
}

pub fn wait_jobs(
    job_array: &[Job],
    running_jobs: &mut usize,
    spooldir: &str,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    while *running_jobs > 0 {
        wait_signal()?;
        if let Ok(true) = GOT_SIGCHLD.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            tend_children(job_array, running_jobs, spooldir, year, month, day_of_month)?;
        }
        if GOT_SIGUSR1.load(Ordering::Relaxed) {
            orderly_termination(job_array, running_jobs, spooldir, year, month, day_of_month)?;
        }
    }

    Ok(())
}

pub fn wait_children(
    job_array: &[Job],
    running_jobs: &mut usize,
    spooldir: &str,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    while *running_jobs > 0 {
        wait_signal()?;
        if let Ok(true) = GOT_SIGCHLD.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            tend_children(job_array, running_jobs, spooldir, year, month, day_of_month)?;
        }
        if let Ok(true) = GOT_SIGUSR1.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            debug!("Received SIGUSR1");
        }
    }

    Ok(())
}

fn orderly_termination(
    job_array: &[Job],
    running_jobs: &mut usize,
    spooldir: &str,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    debug!("Received SIGUSR1");
    GOT_SIGUSR1.store(false, Ordering::Relaxed);
    wait_children(job_array, running_jobs, spooldir, year, month, day_of_month)?;
    debug!("Exited");
    Ok(())
}

pub fn xsleep(
    secs: i64,
    job_array: &[Job],
    running_jobs: &mut usize,
    spooldir: &str,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    if secs == 0 {
        return Ok(());
    }
    // TODO: re-review this, and the alarm more specifically
    let start = SystemTime::now();
    while keep_waiting(start, secs) {
        wait_signal()?;
        if let Ok(true) = GOT_SIGCHLD.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            tend_children(job_array, running_jobs, spooldir, year, month, day_of_month)?;
        }
        if GOT_SIGUSR1.load(Ordering::Relaxed) {
            orderly_termination(job_array, running_jobs, spooldir, year, month, day_of_month)?;
        }
    }
    GOT_SIGALRM.store(false, Ordering::Relaxed);

    Ok(())
}

fn keep_waiting(start: SystemTime, secs: i64) -> bool {
    if let Ok(duration) = start.elapsed() {
        return duration.as_secs() < secs.cast_unsigned();
    }
    true
}

pub fn time_till(start_sec: i64, delay: u32, now: bool) -> i64 {
    if now {
        return 0;
    }

    let job_time = start_sec.saturating_add(i64::from(delay).saturating_mul(60));

    if job_time <= start_sec {
        return 0;
    }
    job_time.saturating_sub(start_sec)
}

fn xwait(pid: Pid) -> ProcessResult<Option<i32>> {
    // Check if the child process has finished, returning its exit status if it has
    match waitpid(pid, Some(WaitPidFlag::WNOHANG)) {
        Ok(WaitStatus::Exited(_, status)) => Ok(Some(status)),
        Ok(WaitStatus::Signaled(_, _signal, _)) => Ok(Some(1)),
        Ok(_) => Ok(None), // Still running
        Err(err) => Err(CriticalError::WaitPid(err)),
    }
}

fn tend_job(
    job: &Job,
    status: i32,
    running_jobs: &mut usize,
    spooldir: &str,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    let fd = open_timestamp_file(spooldir, Rc::clone(&job.identifier))?;
    update_timestamp_file(fd, Rc::clone(&job.identifier), year, month, day_of_month)?;

    // TODO: Most of this is not correct, status is handled completely different.
    match status {
        0 => info!("Job `{}` terminated", &job.identifier),
        _ if status > 0 => info!("Job `{}` terminated (exit status: {})", &job.identifier, status),
        _ => info!("Job `{}` terminated due to signal {}", &job.identifier, status),
    }

    job.pid.set(None);

    *running_jobs = running_jobs.saturating_sub(1);

    Ok(())
}

fn tend_children(
    job_array: &[Job],
    running_jobs: &mut usize,
    spooldir: &str,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    // Handles SIGCHLD and cleans up zombie processes
    for job in job_array {
        if let Some(pid) = job.pid.get()
            && let Some(status) = xwait(pid)?
        {
            tend_job(job, status, running_jobs, spooldir, year, month, day_of_month)?;
        }
    }

    Ok(())
}

fn x_put_env(env_string: &str) -> ProcessResult<()> {
    // must succeed, otherwise it's not a valid env variable string
    if let Some(index) = env_string.find('=') {
        let (key, unstripped_value) = env_string.split_at(index);
        #[allow(
            clippy::string_slice,
            reason = "wrong utf-8 char slicing on index doesn't happen on '=' char"
        )]
        let value = &unstripped_value[1..];

        // set_var can panic, so run checks before that
        if !key.is_empty() && !key.contains('\0') && !value.contains('\0') {
            // SAFETY: This is safe to call in a single thread.
            // Everything runs sequentially and env vars are read only at a later stage in run_job
            unsafe {
                env::set_var(key, value);
            }
            return Ok(());
        }
    }

    Err(CriticalError::SetEnv)
}

fn setup_env(job: &Job) -> ProcessResult<()> {
    for env in get_environment_variables(job.env_variables_stop_at)? {
        x_put_env(env.as_str())?;
    }

    Ok(())
}

pub fn launch_job(job: &Job, running_jobs: &mut usize) -> ProcessResult<()> {
    let _hostname = unistd::gethostname().unwrap_or("unknown machine".into());

    // Setup the environment for the job according to /etc/anacrontab.
    // This could be done with execve in run_job but then the place where it can fail is not here.
    setup_env(job)?;

    // SAFETY: forking in order to start the job in another process.
    // This is fine since no weird other things are happening and this is single-threaded.
    unsafe {
        match fork().map_err(|_| CriticalError::Fork)? {
            ForkResult::Child => {
                set_in_background(true);
                run_job(&job.command)?;
                return Ok(());
            }
            ForkResult::Parent { child } => {
                info!("Job `{}` started", &job.identifier);
                job.pid.set(Some(child));
            }
        }
    }

    *running_jobs = running_jobs.saturating_add(1);

    Ok(())
}

#[allow(
    clippy::undocumented_unsafe_blocks,
    reason = "Using libc for all signal handling with the exact same logic as the original anacron."
)]
pub fn reset_sigproc() -> ProcessResult<()> {
    let null: *mut sigset_t = ptr::null_mut();

    unsafe {
        let mut old_sigmask: sigset_t = mem::zeroed();
        check_c_error(sigprocmask(0, null, &raw mut old_sigmask), CriticalError::SigSet)?;
    }

    Ok(())
}

fn run_job(command: &str) -> ProcessResult<()> {
    if chdir("/").is_err() {
        return Err(CriticalError::NavigateRoot);
    }

    // SAFETY: signal handling using libc
    unsafe {
        let mut old_sigmask: sigset_t = mem::zeroed(); // TODO: this needs to be set global somehow
        let null: *mut sigset_t = ptr::null_mut();

        check_c_error(
            sigprocmask(SIG_SETMASK, &raw mut old_sigmask, null),
            CriticalError::SigProcMask,
        )?;
    }

    disable_log();

    run_command(command)?;

    Ok(())
}

#[allow(
    clippy::unwrap_used,
    reason = "shell and arg1 are hardcoded cstring values that can't fail"
)]
fn run_command(command: &str) -> ProcessResult<()> {
    const NULL: *mut c_char = ptr::null_mut();
    let shell = CString::new("/bin/sh").unwrap();
    let arg1 = CString::new("-c").unwrap();

    if let Ok(c_str_command) = CString::new(command) {
        // There is no execl in the nix crate.

        // SAFETY: use the EXACT same functionality as the original anacron to run a command.
        // This results in weird behavior, see how exec works in <https://pubs.opengroup.org/onlinepubs/9699919799/functions/exec.html>
        // but nothing critically bad can happen since every job is isolated in its own process.
        unsafe {
            let _return_code = libc::execl(
                shell.as_ptr(),
                shell.as_ptr(),
                arg1.as_ptr(),
                c_str_command.as_ptr(),
                NULL,
            );
        }

        // The code never actually reaches beyond this point in case execl is successfully called,
        // regardless of whether the jobcommand fails or succeeds.
        // I believe the implementation of execv in nix is wrong and never returns Err(Errno::last()).
        return Err(CriticalError::ExeclRun);
    }

    Err(CriticalError::Command(Rc::from(command)))
}

fn parse_timestamp(seconds: i64) -> ProcessResult<DateTime<Local>> {
    match Local.timestamp_opt(seconds, 0) {
        MappedLocalTime::Single(ts) => Ok(ts),
        MappedLocalTime::None => Err(CriticalError::TimestampParse(seconds)),
        MappedLocalTime::Ambiguous(_, _) => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_run_command() {
        // SAFETY: a fork is required for this test, otherwise it breaks the whole testing suite
        unsafe {
            match fork().unwrap() {
                ForkResult::Child => {
                    // the command itself actually doesn't matter, will succeed with /bin/false too.
                    assert!(run_command("/bin/true").is_ok());
                }
                ForkResult::Parent { .. } => (),
            }
        }
    }
}
