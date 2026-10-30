use std::{
    env,
    ffi::CString,
    os::{
        fd::{AsFd as _, OwnedFd},
        raw::c_int,
    },
    process,
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

use log::{debug, info};
use nix::{
    sys::{
        signal::{SaFlags, SigAction, SigHandler, SigSet, SigmaskHow, Signal, sigaction, sigprocmask},
        wait::{WaitPidFlag, WaitStatus, waitpid},
    },
    unistd::{ForkResult, Pid, alarm, chdir, execv, fork},
};
use time::OffsetDateTime;

use crate::{
    cli::CliArgs,
    error::{CriticalError, ProcessResult},
    gregor::{
        Start, day_num, days_last_month, days_last_year, days_this_month, days_this_year, get_current_seconds,
        local_datetime,
    },
    logging::set_log_in_background,
    ops::{TsBuf, lock_file, open_timestamp_file, read_timestamp_file, update_timestamp_file},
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

    let ts_buf = read_timestamp_file(fd.as_fd())
        .map_err(|io_err| CriticalError::TsFileRead(Rc::clone(&job.identifier), io_err))?;

    // Is it too early?
    if let TsBuf::Buf(buf) = ts_buf
        && !cli_args.update_only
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
            debug!("Skip job {}", job.identifier);
            // yes, skip job
            return Ok(None);
        }

        // If it's a named period.
        if !matches!(job.period, Period::Days(_)) {
            let period: i32;
            let bypass: i32;

            match job.period {
                Period::Monthly => {
                    period = days_last_month(start.year, start.month);
                    bypass = days_this_month(start.year, start.month);
                }
                Period::Yearly => {
                    period = days_last_year(start.year);
                    bypass = days_this_year(start.year);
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
                debug!("Skip job {}", job.identifier);
                return Ok(None);
            }
        }

        let jobtime = start.seconds.saturating_add(i64::from(job.delay).saturating_mul(60));

        let ts = parse_timestamp(jobtime)?;

        if let Some(pref_hour) = preferred_hour
            && !cli_args.now
            && u32::from(ts.hour()) != pref_hour
        {
            debug!(
                "The job's {} preferred hour {} was missed, skipping the job.",
                job.identifier, pref_hour
            );

            return Ok(None);
        }

        if let (Some(start_hours_defined), Some(end_hours_defined)) = (start_hours, start_hours_end)
            && !cli_args.now
            && (u32::from(ts.hour()) < start_hours_defined || u32::from(ts.hour()) >= end_hours_defined)
        {
            debug!(
                "The job `{}` falls out of the {:02}:00-{:02}:00 hours range, skipping.",
                job.identifier, start_hours_defined, end_hours_defined
            );
            return Ok(None);
        }
    }

    debug!("Not skipping job {}", job.identifier);

    // no! try to grab the lock
    if lock_file(fd.as_fd())? {
        debug!("Grab the lock");
        Ok(Some(fd))
    } else {
        info!("Job `{}` locked by another anacron - skipping.", job.identifier);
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
fn fake_job(ident: Rc<str>, fd: OwnedFd, year: i32, month: u32, day_of_month: u32) -> ProcessResult<()> {
    update_timestamp_file(fd, Rc::clone(&ident), year, month, day_of_month)?;
    info!("Updated timestamp for job `{ident}` to {year:04}{month:02}{day_of_month:02}.");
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
            info!("Will run job `{}`.", job.identifier);
        } else {
            info!("Will run job `{}` in {} min.", job.identifier, job.delay);
        }
    }

    if serialize && !jobs.is_empty() {
        info!("Jobs will be executed sequentially.");
    }
}

pub fn set_signal_handling() -> ProcessResult<()> {
    let mut sigset = SigSet::empty();

    sigset.clear();
    sigset.add(Signal::SIGALRM);
    sigset.add(Signal::SIGCHLD);
    sigset.add(Signal::SIGUSR1);
    sigprocmask(SigmaskHow::SIG_BLOCK, Some(&sigset), None).map_err(|_| CriticalError::SigProcMask)?;

    setup_sig_handler(
        Signal::SIGALRM,
        SigHandler::Handler(handle_sigalrm),
        sigset,
        SaFlags::empty(),
    )?;
    setup_sig_handler(
        Signal::SIGCHLD,
        SigHandler::Handler(handle_sigchld),
        sigset,
        SaFlags::SA_NOCLDSTOP,
    )?;
    setup_sig_handler(
        Signal::SIGUSR1,
        SigHandler::Handler(handle_sigusr1),
        sigset,
        SaFlags::empty(),
    )?;

    Ok(())
}

#[allow(
    clippy::arithmetic_side_effects,
    reason = "Calculating date from ascii characters is unittested."
)]
fn parse_bytes_ymd(buf: [u8; 8]) -> (i32, i32, i32) {
    let digit = |byte: u8| i32::from(byte.saturating_sub(b'0'));
    let year = digit(buf[0]) * 1000 + digit(buf[1]) * 100 + digit(buf[2]) * 10 + digit(buf[3]);
    let month = digit(buf[4]) * 10 + digit(buf[5]);
    let day = digit(buf[6]) * 10 + digit(buf[7]);
    (year, month, day)
}

fn wait_signal() -> ProcessResult<()> {
    let mut sigset = SigSet::empty();

    sigprocmask(SigmaskHow::SIG_BLOCK, None, Some(&mut sigset)).map_err(|_| CriticalError::SigProcMask)?;
    sigset.remove(Signal::SIGALRM);
    sigset.remove(Signal::SIGCHLD);
    sigset.remove(Signal::SIGUSR1);
    sigset.suspend().map_err(|_| CriticalError::SigSet)?;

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

pub fn wait_jobs(job_array: &[Job], running_jobs: &mut usize, start: &Start) -> ProcessResult<Exit> {
    while *running_jobs > 0 {
        wait_signal()?;
        if let Ok(true) = GOT_SIGCHLD.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            tend_children(job_array, running_jobs, start)?;
        }
        if GOT_SIGUSR1.load(Ordering::Relaxed) && orderly_termination(job_array, running_jobs, start)? {
            return Ok(true);
        }
    }

    Ok(false)
}

pub fn wait_children(job_array: &[Job], running_jobs: &mut usize, start: &Start) -> ProcessResult<()> {
    while *running_jobs > 0 {
        wait_signal()?;
        if let Ok(true) = GOT_SIGCHLD.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            tend_children(job_array, running_jobs, start)?;
        }
        if let Ok(true) = GOT_SIGUSR1.compare_exchange(true, false, Ordering::Acquire, Ordering::Relaxed) {
            debug!("Received SIGUSR1");
        }
    }

    Ok(())
}

fn orderly_termination(job_array: &[Job], running_jobs: &mut usize, start: &Start) -> ProcessResult<Exit> {
    debug!("Received SIGUSR1");
    GOT_SIGUSR1.store(false, Ordering::Relaxed);
    wait_children(job_array, running_jobs, start)?;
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
            tend_children(job_array, running_jobs, start)?;
        }
        if GOT_SIGUSR1.load(Ordering::Relaxed) && orderly_termination(job_array, running_jobs, start)? {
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
    time_till_at(start, delay, job_ident, get_current_seconds())
}

fn time_till_at(start: &Start, delay: u32, job_ident: &str, time_now: i64) -> u32 {
    let job_time = start.seconds.saturating_add(i64::from(delay).saturating_mul(60));

    if job_time < time_now {
        return 0;
    }

    if job_time.saturating_sub(time_now) > 3600 * 24 {
        info!("System time manipulation detected, job `{job_ident}` will run immediately");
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

fn tend_job(job: &Job, status: i32, running_jobs: &mut usize, start: &Start) -> ProcessResult<()> {
    let fd = job
        .file_descriptor
        .take()
        .ok_or(CriticalError::GetFileDescriptor(Rc::clone(&job.identifier)))?;
    update_timestamp_file(
        fd,
        Rc::clone(&job.identifier),
        start.year,
        start.month,
        start.day_of_month,
    )?;

    match status {
        0 => info!("Job `{}` terminated", job.identifier),
        _ if status >= SIGNAL_EXIT_CODE_START => info!("Job `{}` terminated due to signal {}", job.identifier, status),
        _ if status > 0 => info!("Job `{}` terminated (exit status: {})", job.identifier, status),
        _ => info!("Job `{}` terminated abnormally", job.identifier),
    }

    job.pid.set(None);

    *running_jobs = running_jobs.saturating_sub(1);

    Ok(())
}

fn tend_children(job_array: &[Job], running_jobs: &mut usize, start: &Start) -> ProcessResult<()> {
    // Handles SIGCHLD and cleans up zombie processes
    for job in job_array {
        if let Some(pid) = job.pid.get()
            && let Some(status) = xwait(pid)?
        {
            tend_job(job, status, running_jobs, start)?;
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
                info!("Job `{}` started", job.identifier);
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

    set_log_in_background();

    run_command(command)?;

    Ok(())
}

#[allow(
    clippy::unwrap_used,
    reason = "Shell and arg1 are hardcoded cstring values that can't fail."
)]
fn run_command(command: &str) -> ProcessResult<()> {
    let shell = CString::new("/bin/sh").unwrap();
    let arg1 = CString::new("-c").unwrap();

    if let Ok(c_str_command) = CString::new(command) {
        // There is no execl in the nix crate, but execv is functionally the same.
        // This results in weird behavior, see how exec works in <https://pubs.opengroup.org/onlinepubs/9699919799/functions/exec.html>.
        let result = execv(&shell, &[&shell, &arg1, &c_str_command]);

        // The code never actually reaches beyond this point in case execv is successfully called,
        // regardless of whether the jobcommand fails or succeeds.
        return result.map(|_| ()).map_err(|_| CriticalError::ExeclRun);
    }

    Err(CriticalError::Command(Rc::from(command)))
}

fn parse_timestamp(seconds: i64) -> ProcessResult<OffsetDateTime> {
    let utc = OffsetDateTime::from_unix_timestamp(seconds).map_err(|_| CriticalError::TimestampParse(seconds))?;
    local_datetime(utc)
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, error::Error, fs, process::Command};

    use super::*;

    #[test]
    fn test_parse_bytes_ymd() {
        for (str_in, result) in [
            ("20260513", (2026, 5, 13)),
            ("20041201", (2004, 12, 1)),
            ("99991004", (9999, 10, 4)),
        ] {
            let buf_result: Result<[u8; 8], _> = str_in.as_bytes().try_into();
            assert!(buf_result.is_ok());
            if let Ok(buf) = buf_result {
                assert_eq!(parse_bytes_ymd(buf), result);
            }
        }

        assert_eq!(parse_bytes_ymd([0_u8; 8]), (0, 0, 0));
    }

    #[test]
    fn test_run_command() {
        // SAFETY: a fork is required for this test, otherwise it breaks the whole testing suite
        unsafe {
            #[allow(clippy::unwrap_used, reason = "Allow unwrap in tests.")]
            match fork().unwrap() {
                ForkResult::Child => {
                    // The command itself actually doesn't matter, will succeed with /bin/false too.
                    assert!(run_command("/bin/true").is_ok());
                }
                ForkResult::Parent { .. } => (),
            }
        }
    }

    #[test]
    fn test_time_till_positive_for_future() {
        let now_secs = get_current_seconds();
        let start = Start {
            seconds: now_secs,
            day: 1,
            year: 2025,
            month: 1,
            day_of_month: 1,
        };
        // delay=5 minutes -> job_time is 300 seconds in the future
        let result = time_till(&start, 5, false, "test-job");
        assert!(result > 0, "Expected positive wait time for future job");
        assert!(result <= 300, "Expected at most 300 seconds wait");
    }

    #[test]
    fn test_time_till_returns_zero_for_past() {
        // Using epoch time as seconds means job_time is far in the past
        let start = Start {
            seconds: 0,
            day: 0,
            year: 1970,
            month: 1,
            day_of_month: 1,
        };
        assert_eq!(time_till(&start, 0, false, "test-job"), 0);
    }

    #[test]
    fn test_time_till_returns_zero_when_now() -> ProcessResult<()> {
        let start = Start::record()?;
        assert_eq!(time_till(&start, 10, true, "test-job"), 0);
        assert_eq!(time_till(&start, 0, true, "test-job"), 0);
        Ok(())
    }

    #[test]
    fn test_wait_crosses_2038_boundary() {
        let start = Start {
            seconds: 2_147_483_640,
            day: day_num(2038, 1, 19),
            year: 2038,
            month: 1,
            day_of_month: 19,
        };
        assert_eq!(time_till_at(&start, 1, "test", 2_147_483_647), 53);
        assert_eq!(time_till_at(&start, 1, "test", 2_147_483_648), 52);
        assert_eq!(time_till_at(&start, 1, "test", 2_147_483_700), 0);
    }

    #[test]
    fn test_y2038_local_schedule() -> Result<(), Box<dyn Error>> {
        const CHILD: &str = "ANACRON_Y2038_TEST_CHILD";
        if env::var_os(CHILD).is_none() {
            let executable = env::current_exe()?;
            let mut command = if let Some(runner) = env::var_os("ANACRON_TEST_RUNNER") {
                let mut command = Command::new(runner);
                let _ = command.arg(executable);
                command
            } else {
                Command::new(executable)
            };
            let output = command
                .arg("--exact")
                .arg("scheduling::tests::test_y2038_local_schedule")
                .env(CHILD, "1")
                .env("TZ", "EST5EDT,M3.2.0/2,M11.1.0/2")
                .output()?;
            assert!(
                output.status.success(),
                "child test failed: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return Ok(());
        }

        assert_future_local_times()?;

        let spool = env::temp_dir().join(format!("anacron-y2038-{}", process::id()));
        fs::create_dir(&spool)?;
        let spooldir = spool.to_str().ok_or("spool directory is not UTF-8")?;
        let ident: Rc<str> = Rc::from("job");
        let cli = CliArgs {
            spooldir,
            ..CliArgs::default()
        };
        let start = Start {
            seconds: 2_147_483_580,
            day: day_num(2038, 1, 18),
            year: 2038,
            month: 1,
            day_of_month: 18,
        };
        let mut job = Job {
            arg_num: 0,
            command: String::new(),
            delay: 2,
            env_variables_stop_at: 0,
            file_descriptor: Cell::new(None),
            identifier: Rc::clone(&ident),
            period: Period::Days(1),
            pid: Cell::new(None),
            tab_line: 0,
        };
        let initial_fd = open_timestamp_file(spooldir, Rc::clone(&ident))?;
        update_timestamp_file(initial_fd, Rc::clone(&ident), 2038, 1, 17)?;

        assert!(consider_job(&job, &cli, &start, Some(3), None, None)?.is_none());
        let due_fd = consider_job(&job, &cli, &start, Some(22), Some(22), Some(23))?
            .ok_or("job should be due in the local hour after the boundary")?;
        update_timestamp_file(due_fd, Rc::clone(&ident), start.year, start.month, start.day_of_month)?;
        assert_eq!(fs::read(spool.join("job"))?, b"20380118\n");
        assert!(consider_job(&job, &cli, &start, None, None, None)?.is_none());

        let leap_start = Start {
            seconds: 2_214_190_800,
            day: day_num(2040, 3, 1),
            year: 2040,
            month: 3,
            day_of_month: 1,
        };
        let leap_fd = open_timestamp_file(spooldir, Rc::clone(&ident))?;
        update_timestamp_file(leap_fd, Rc::clone(&ident), 2040, 2, 29)?;
        job.period = Period::Days(2);
        assert!(consider_job(&job, &cli, &leap_start, None, None, None)?.is_none());
        let pre_leap_fd = open_timestamp_file(spooldir, Rc::clone(&ident))?;
        update_timestamp_file(pre_leap_fd, Rc::clone(&ident), 2040, 2, 28)?;
        assert!(consider_job(&job, &cli, &leap_start, None, None, None)?.is_some());

        job.period = Period::Monthly;
        let recent_month_fd = open_timestamp_file(spooldir, Rc::clone(&ident))?;
        update_timestamp_file(recent_month_fd, Rc::clone(&ident), 2040, 2, 2)?;
        assert!(consider_job(&job, &cli, &leap_start, None, None, None)?.is_none());
        let previous_month_fd = open_timestamp_file(spooldir, Rc::clone(&ident))?;
        update_timestamp_file(previous_month_fd, Rc::clone(&ident), 2040, 2, 1)?;
        assert!(consider_job(&job, &cli, &leap_start, None, None, None)?.is_some());

        job.period = Period::Yearly;
        let next_year = Start {
            seconds: 2_240_629_200,
            day: day_num(2041, 1, 1),
            year: 2041,
            month: 1,
            day_of_month: 1,
        };
        let recent_year_fd = open_timestamp_file(spooldir, Rc::clone(&ident))?;
        update_timestamp_file(recent_year_fd, Rc::clone(&ident), 2040, 1, 3)?;
        assert!(consider_job(&job, &cli, &next_year, None, None, None)?.is_none());
        let previous_year_fd = open_timestamp_file(spooldir, Rc::clone(&ident))?;
        update_timestamp_file(previous_year_fd, Rc::clone(&ident), 2040, 1, 1)?;
        assert!(consider_job(&job, &cli, &next_year, None, None, None)?.is_some());
        fs::remove_file(spool.join("job"))?;
        fs::remove_dir(spool)?;
        Ok(())
    }

    fn assert_future_local_times() -> ProcessResult<()> {
        for (seconds, expected) in [
            (2_147_483_647, (2038, 1, 18, 22, 14, 7)),
            (2_147_483_648, (2038, 1, 18, 22, 14, 8)),
            (2_215_061_999, (2040, 3, 11, 1, 59, 59)),
            (2_215_062_000, (2040, 3, 11, 3, 0, 0)),
        ] {
            let dt = parse_timestamp(seconds)?;
            assert_eq!(
                (
                    dt.year(),
                    u8::from(dt.month()),
                    dt.day(),
                    dt.hour(),
                    dt.minute(),
                    dt.second()
                ),
                expected
            );
        }
        Ok(())
    }
}
