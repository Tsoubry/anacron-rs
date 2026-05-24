use std::{
    env,
    ffi::CString,
    os::{
        fd::{AsFd as _, OwnedFd},
        raw::{c_char, c_int},
    },
    process, ptr,
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

use chrono::{DateTime, Local, MappedLocalTime, TimeZone as _, Timelike as _};
use log::{debug, info};
use nix::{
    sys::{
        signal::{SaFlags, SigAction, SigHandler, SigSet, SigmaskHow, Signal, sigaction, sigprocmask},
        wait::{WaitPidFlag, WaitStatus, waitpid},
    },
    unistd::{self, ForkResult, Pid, alarm, chdir, fork},
};

use crate::{
    cli::CliArgs,
    error::{CriticalError, ProcessResult},
    gregor::{Start, day_num, days_last_month, days_last_year, days_this_month, days_this_year, get_current_seconds},
    logging::disable_log,
    ops::{lock_file, open_timestamp_file, read_timestamp_file, update_timestamp_file},
    tabfile::{EnvVars, Job, Period, get_environment_variables_slice},
};

const SIGNAL_EXIT_CODE_START: i32 = 128;

static OLD_SIGMASK: OnceLock<SigSet> = OnceLock::new();

static PRIMARY_PID: AtomicU32 = AtomicU32::new(0); // Safe initial value, anacron will never get this process id.

static GOT_SIGALRM: AtomicBool = AtomicBool::new(false);
static GOT_SIGCHLD: AtomicBool = AtomicBool::new(false);
static GOT_SIGUSR1: AtomicBool = AtomicBool::new(false);

type Exit = bool;

pub fn consider_job(
    job: &Job,
    cli_args: &CliArgs,
    start: &Start,
    preferred_hour: Option<u32>,
    start_hours: Option<u32>,
    start_hours_end: Option<u32>,
) -> ProcessResult<Option<OwnedFd>> {
    let fd = open_timestamp_file(cli_args.spooldir, Rc::clone(&job.identifier))?;

    // Is it too early?
    if let Ok(buf) = read_timestamp_file(fd.as_fd())
        && !cli_args.force
    {
        let (year, month, day) = parse_bytes_ymd(buf);
        let day_number = day_num(year, month, day);

        let day_delta = start.day.saturating_sub(day_number);

        let period_days = match job.period {
            Period::Days(days) => days,
            Period::Daily | Period::Monthly | Period::Weekly | Period::Yearly => 0,
        };

        // if day_delta is negative, we assume there was a clock skew and re-run any affected jobs
        // otherwise we check if the job's time has come
        if day_delta >= 0 && day_delta < (period_days.cast_signed()) {
            // yes, skip job
            return Ok(None);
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
                return Ok(None);
            }
        }

        let jobtime = start.seconds.saturating_add(i64::from(job.delay).saturating_mul(60));

        let ts = parse_timestamp(jobtime)?;

        if let Some(pref_hour) = preferred_hour
            && !cli_args.now
            && ts.hour() != pref_hour
        {
            debug!(
                "The job's {} preferred hour {} was missed, skipping the job.",
                &job.identifier, pref_hour
            );

            return Ok(None);
        }

        if let (Some(start_hours_defined), Some(end_hours_defined)) = (start_hours, start_hours_end)
            && !cli_args.now
            && (ts.hour() < start_hours_defined || ts.hour() >= end_hours_defined)
        {
            debug!(
                "The job `{}' falls out of the {:02}:00-{:02}:00 hours range, skipping.",
                &job.identifier, start_hours_defined, end_hours_defined
            );
            return Ok(None);
        }
    }

    // no! try to grab the lock
    if lock_file(fd.as_fd())? {
        Ok(Some(fd))
    } else {
        info!("Job `{}' locked by another anacron - skipping.", job.identifier);
        Ok(None)
    }
}

pub fn set_primary_pid() {
    PRIMARY_PID.store(process::id(), Ordering::Relaxed);
}

pub fn get_primary_pid() -> u32 {
    PRIMARY_PID.load(Ordering::Relaxed)
}

#[allow(clippy::needless_pass_by_value, reason = "False positive.")]
pub fn fake_job(ident: Rc<str>, fd: OwnedFd, year: i32, month: u32, day_of_month: u32) -> ProcessResult<()> {
    update_timestamp_file(fd, Rc::clone(&ident), year, month, day_of_month)?;
    info!("Updated timestamp for job '{ident}' to {year:04}{month:02}{day_of_month:02}.");
    Ok(())
}

pub fn fake_jobs(jobs: Box<[Job]>, start: &Start) -> ProcessResult<()> {
    for job in jobs {
        let fd = job
            .file_descriptor
            .take()
            .ok_or(CriticalError::GetFileDescriptor(Rc::clone(&job.identifier)))?;
        fake_job(job.identifier, fd, start.year, start.month, start.day_of_month)?;
    }

    Ok(())
}

pub fn explain_intentions(jobs: &[Job], now: bool, serialize: bool) {
    for job in jobs {
        if now {
            info!("Will run job {}.", job.identifier);
        } else {
            info!("Will run job `{}' in {} min.", job.identifier, job.delay);
        }
    }

    if serialize && !jobs.is_empty() {
        info!("Jobs will be executed sequentially.");
    }
}

pub fn set_signal_handling() -> ProcessResult<()> {
    let mut ss = SigSet::empty();

    ss.clear();
    ss.add(Signal::SIGALRM);
    ss.add(Signal::SIGCHLD);
    ss.add(Signal::SIGUSR1);
    sigprocmask(SigmaskHow::SIG_BLOCK, Some(&ss), None).map_err(|_| CriticalError::SigProcMask)?;

    setup_sig_handler(
        Signal::SIGALRM,
        SigHandler::Handler(handle_sigalrm),
        ss,
        SaFlags::empty(),
    )?;
    setup_sig_handler(
        Signal::SIGCHLD,
        SigHandler::Handler(handle_sigchld),
        ss,
        SaFlags::SA_NOCLDSTOP,
    )?;
    setup_sig_handler(
        Signal::SIGUSR1,
        SigHandler::Handler(handle_sigusr1),
        ss,
        SaFlags::empty(),
    )?;

    Ok(())
}

#[allow(
    clippy::arithmetic_side_effects,
    reason = "Calculating date from ascii characters is unittested."
)]
fn parse_bytes_ymd(buf: [u8; 8]) -> (i32, i32, i32) {
    let digit = |byte: u8| i32::from(byte - b'0');
    let year = digit(buf[0]) * 1000 + digit(buf[1]) * 100 + digit(buf[2]) * 10 + digit(buf[3]);
    let month = digit(buf[4]) * 10 + digit(buf[5]);
    let day = digit(buf[6]) * 10 + digit(buf[7]);
    (year, month, day)
}

fn wait_signal() -> ProcessResult<()> {
    let mut ss = SigSet::empty();

    sigprocmask(SigmaskHow::SIG_BLOCK, None, Some(&mut ss)).map_err(|_| CriticalError::SigProcMask)?;
    ss.remove(Signal::SIGALRM);
    ss.remove(Signal::SIGCHLD);
    ss.remove(Signal::SIGUSR1);
    ss.suspend().map_err(|_| CriticalError::SigSet)?;

    Ok(())
}

extern "C" fn handle_sigalrm(_unused: c_int) {
    GOT_SIGALRM.store(true, Ordering::Relaxed);
}

extern "C" fn handle_sigchld(_unused: c_int) {
    GOT_SIGCHLD.store(true, Ordering::Relaxed);
}

extern "C" fn handle_sigusr1(_unused: c_int) {
    GOT_SIGUSR1.store(true, Ordering::Relaxed);
}

fn setup_sig_handler(signum: Signal, handler: SigHandler, sigset: SigSet, flags: SaFlags) -> ProcessResult<()> {
    let new = SigAction::new(handler, flags, sigset);

    // SAFETY: signal handling is the same as the original anacron
    let _ = unsafe { sigaction(signum, &new) }.map_err(|_| CriticalError::SigAction)?;

    Ok(())
}

pub fn wait_jobs(
    job_array: &[Job],
    running_jobs: &mut usize,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<Exit> {
    while *running_jobs > 0 {
        wait_signal()?;
        if let Ok(true) = GOT_SIGCHLD.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            tend_children(job_array, running_jobs, year, month, day_of_month)?;
        }
        if GOT_SIGUSR1.load(Ordering::Relaxed)
            && orderly_termination(job_array, running_jobs, year, month, day_of_month)?
        {
            return Ok(true);
        }
    }

    Ok(false)
}

pub fn wait_children(
    job_array: &[Job],
    running_jobs: &mut usize,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    while *running_jobs > 0 {
        wait_signal()?;
        if let Ok(true) = GOT_SIGCHLD.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            tend_children(job_array, running_jobs, year, month, day_of_month)?;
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
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<Exit> {
    debug!("Received SIGUSR1");
    GOT_SIGUSR1.store(false, Ordering::Relaxed);
    wait_children(job_array, running_jobs, year, month, day_of_month)?;
    debug!("Exited");
    Ok(true)
}

pub fn xsleep(secs: u32, job_array: &[Job], running_jobs: &mut usize, start: &Start) -> ProcessResult<Exit> {
    if secs == 0 {
        return Ok(false);
    }
    let _ = alarm::set(secs);
    while !GOT_SIGALRM.load(Ordering::Relaxed) {
        wait_signal()?;
        if let Ok(true) = GOT_SIGCHLD.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            tend_children(job_array, running_jobs, start.year, start.month, start.day_of_month)?;
        }
        if GOT_SIGUSR1.load(Ordering::Relaxed)
            && orderly_termination(job_array, running_jobs, start.year, start.month, start.day_of_month)?
        {
            return Ok(true);
        }
    }
    GOT_SIGALRM.store(false, Ordering::Relaxed);

    Ok(false)
}

pub fn time_till(start: &Start, delay: u32, now: bool, job_ident: &str) -> u32 {
    if now {
        return 0;
    }

    let time_now = get_current_seconds();

    let job_time = start.seconds.saturating_add(i64::from(delay).saturating_mul(60));

    if job_time < time_now {
        return 0;
    }

    if job_time.saturating_sub(time_now) > 3600 * 24 {
        info!("System time manipulation detected, job `{job_ident}' will run immediately");
        return 0;
    }

    job_time.saturating_sub(time_now).try_into().unwrap_or(u32::MAX)
}

fn xwait(pid: Pid) -> ProcessResult<Option<i32>> {
    // Check if the child process has finished, returning its exit status if it has
    match waitpid(pid, Some(WaitPidFlag::WNOHANG)) {
        Ok(WaitStatus::Exited(_, status)) => Ok(Some(status)),
        Ok(WaitStatus::Signaled(_, signal, _)) => Ok(Some(signal_to_exitcode(signal))),
        Ok(_) => Ok(None), // Still running
        Err(err) => Err(CriticalError::WaitPid(err)),
    }
}

fn signal_to_exitcode(signal: Signal) -> i32 {
    (signal as i32)
        .checked_add(SIGNAL_EXIT_CODE_START)
        .unwrap_or(SIGNAL_EXIT_CODE_START)
}

fn tend_job(
    job: &Job,
    status: i32,
    running_jobs: &mut usize,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    let fd = job
        .file_descriptor
        .take()
        .ok_or(CriticalError::GetFileDescriptor(Rc::clone(&job.identifier)))?;
    update_timestamp_file(fd, Rc::clone(&job.identifier), year, month, day_of_month)?;

    match status {
        0 => info!("Job `{}` terminated", &job.identifier),
        _ if status >= SIGNAL_EXIT_CODE_START => info!("Job `{}` terminated due to signal {}", &job.identifier, status),
        _ if status > 0 => info!("Job `{}` terminated (exit status: {})", &job.identifier, status),
        _ => info!("Job `{}` terminated abnormally", &job.identifier),
    }

    job.pid.set(None);

    *running_jobs = running_jobs.saturating_sub(1);

    Ok(())
}

fn tend_children(
    job_array: &[Job],
    running_jobs: &mut usize,
    year: i32,
    month: u32,
    day_of_month: u32,
) -> ProcessResult<()> {
    // Handles SIGCHLD and cleans up zombie processes
    for job in job_array {
        if let Some(pid) = job.pid.get()
            && let Some(status) = xwait(pid)?
        {
            tend_job(job, status, running_jobs, year, month, day_of_month)?;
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
            reason = "Wrong utf-8 char slicing on index doesn't happen on '=' char."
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

fn setup_env(job: &Job, env_vars: &EnvVars) -> ProcessResult<()> {
    for env in get_environment_variables_slice(env_vars, job.env_variables_stop_at)? {
        x_put_env(env.as_str())?;
    }

    Ok(())
}

pub fn launch_job(job: &Job, env_vars: &EnvVars, running_jobs: &mut usize) -> ProcessResult<()> {
    let _hostname = unistd::gethostname().unwrap_or("unknown machine".into()); // TODO: unused

    // Setup the environment for the job according to /etc/anacrontab.
    // This could be done with execve in run_job but then the place where it can fail is not here.
    setup_env(job, env_vars)?;

    // SAFETY: forking in order to start the job in another process.
    // This is fine since no weird other things are happening and this is single-threaded.
    unsafe {
        match fork().map_err(|_| CriticalError::Fork)? {
            ForkResult::Child => {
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
    clippy::expect_used,
    reason = "Failure to access static oncelocks should never happen, otherwise there's a logic error in the app."
)]
pub fn reset_sigproc() -> ProcessResult<()> {
    let mut old_sigmask = SigSet::empty();

    sigprocmask(SigmaskHow::SIG_BLOCK, None, Some(&mut old_sigmask)).map_err(|_| CriticalError::SigSet)?;

    OLD_SIGMASK
        .set(old_sigmask)
        .expect("Can't set old_sigmask, this should never happen!");

    Ok(())
}

fn run_job(command: &str) -> ProcessResult<()> {
    if chdir("/").is_err() {
        return Err(CriticalError::NavigateRoot);
    }

    sigprocmask(SigmaskHow::SIG_SETMASK, OLD_SIGMASK.get(), None).map_err(|_| CriticalError::SigProcMask)?;

    disable_log(); // TODO: this isn't working correctly

    run_command(command)?;

    Ok(())
}

#[allow(
    clippy::unwrap_used,
    reason = "Shell and arg1 are hardcoded cstring values that can't fail."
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
    fn test_parse_bytes_ymd() {
        for (str_in, result) in [
            ("20260513", (2026, 5, 13)),
            ("20041201", (2004, 12, 1)),
            ("99991004", (9999, 10, 4)),
        ] {
            let buf: [u8; 8] = str_in.as_bytes().try_into().expect("parse into bytes failed");
            assert_eq!(parse_bytes_ymd(buf), result)
        }
    }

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
