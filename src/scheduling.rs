use std::{
    ffi::CString,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::sleep,
    time::{Duration, SystemTime},
};

use chrono::{Days, Local, TimeZone, Timelike};
use log::{debug, info};
use nix::{
    sys::wait::{WaitPidFlag, WaitStatus, waitpid},
    unistd::{self, ForkResult, Pid, chdir, execv, fork},
};
use signal_hook::{consts::signal::*, flag};

use crate::{
    DAY_NOW, START_SECONDS,
    cli::{self, CliArgs},
    error::{CriticalError, ProcessResult},
    gregor::{day_num, days_last_month, days_last_year, days_this_month, days_this_year, get_current_date},
    ops::{lock_file, open_timestamp_file, read_timestamp_file, update_timestamp_file},
    tabfile::{Job, Period},
};

static GOT_SIGALRM: AtomicBool = AtomicBool::new(false);
static GOT_SIGCHLD: AtomicBool = AtomicBool::new(false);
static GOT_SIGUSR1: AtomicBool = AtomicBool::new(false);

pub fn consider_job(job: &Job, cli_args: &CliArgs, preferred_hour: &Option<u32>) -> bool {
    let fd = open_timestamp_file(cli_args.spooldir, &job.identifier);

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

        let day_delta = DAY_NOW.get().expect("Can't get days, this should never happen!") - day_number;

        let period_days = match job.period {
            Period::Days(days) => days,
            _ => 0,
        };

        // if day_delta is negative, we assume there was a clock skew and re-run any affected jobs
        // otherwise we check if the job's time has come
        if day_delta >= 0 && day_delta < (period_days as i32) {
            // yes, skip job
            return false;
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
            };

            println!("Checking against {} with {}", day_delta, period);
            if day_delta < period && day_delta != bypass {
                return false;
            }
        }

        // let jobtime = start_sec + jr->delay * 60;
        let jobtime = START_SECONDS
            .get()
            .expect("Can't get seconds, this should never happen!")
            + job.delay as u64 * 60;

        let ts = Local.timestamp_opt(jobtime as i64, 0).unwrap(); // TODO: remove chrono dependeny once possible

        if let Some(pref_hour) = preferred_hour
            && !cli_args.now
            && &ts.hour() != pref_hour
        {
            debug!(
                "The job's {} preferred hour {} was missed, skipping the job.",
                &job.identifier, pref_hour
            );
            return false;
        }

        todo!()

        // if (!now && range_start != -1 && range_stop != -1 &&
        // 	(t->tm_hour < range_start || t->tm_hour >= range_stop))
        // {
        // 	Debug(("The job `%s' falls out of the %02d:00-%02d:00 hours range, skipping.",
        // 		jr->ident, range_start, range_stop));
        // 	xclose (jr->timestamp_fd);
        // 	return 0;
        // }
        //           }

        //           /* no! try to grab the lock */
        //           if (lock_file(jr->timestamp_fd)) return 1;  /* success */

        //           /* didn't get lock */
        //           xclose(jr->timestamp_fd);
        //           explain("Job `%s' locked by another anacron - skipping", jr->ident);
        //           return 0;
    };

    // no! try to grab the lock
    if lock_file(fd) {
        return true;
    };

    // didn't get lock
    info!("Job `{}' locked by another anacron - skipping", job.identifier.as_str());
    return false;
}

pub fn fake_job(spooldir: &str, ident: &str, year: i32, month: u32, day_of_month: u32) {
    // no locking needed
    let fd = open_timestamp_file(spooldir, ident);
    update_timestamp_file(fd, year, month, day_of_month);
    info!(
        "Updated timestamp for job '{ident}' to {:04}{:02}{:02}",
        year, month, day_of_month
    );
}

pub fn fake_jobs(jobs: &[Job], spooldir: &str, start_seconds: u64) {
    jobs.iter().for_each(|job| {
        let now = Local.timestamp_opt(start_seconds as i64, 0).unwrap(); // getting datetime from seconds should never fail
        let (year, month, day) = get_current_date(&now);
        fake_job(spooldir, &job.identifier, year, month, day);
    });
}

pub fn explain_intentations(jobs: &[Job], now: bool, serialize: bool) {
    jobs.iter().for_each(|job| {
        if now {
            info!("Will run job {}", job.identifier);
        } else {
            info!("Will run job `{}' in {} min.", job.identifier, job.delay);
        }
    });

    if serialize {
        info!("Jobs will be executed sequentially");
    }
}

pub fn set_signal_handling() {
    let signals = [SIGALRM, SIGCHLD, SIGUSR1];
    for &sig in &signals {
        flag::register(sig, Arc::new(AtomicBool::new(false))).expect("Failed to set signal handler");
    }
}

fn wait_signal() {
    while !GOT_SIGALRM.load(Ordering::Relaxed)
        && !GOT_SIGCHLD.load(Ordering::Relaxed)
        && !GOT_SIGUSR1.load(Ordering::Relaxed)
    {
        sleep(Duration::from_millis(100));
    }
}

pub fn wait_jobs(
    job_array: &mut [Job],
    running_jobs: &mut usize,
    spooldir: &str,
    year: i32,
    month: u32,
    day_of_month: u32,
) {
    while *running_jobs > 0 {
        wait_signal();
        if GOT_SIGCHLD.swap(false, Ordering::Relaxed) {
            tend_children(job_array, running_jobs, spooldir, year, month, day_of_month);
        }
        if GOT_SIGUSR1.load(Ordering::Relaxed) {
            orderly_termination(running_jobs);
        }
    }
}

pub fn wait_children(running_jobs: &mut usize) {
    while *running_jobs > 0 {
        wait_signal();
        if GOT_SIGCHLD.swap(false, Ordering::Relaxed) {
            // tend_children(); TODO
        }
        if GOT_SIGUSR1.swap(false, Ordering::Relaxed) {
            debug!("Received SIGUSR1");
        }
    }
}

fn orderly_termination(running_jobs: &mut usize) -> ProcessResult<'static, ()> {
    debug!("Received SIGUSR1");
    wait_children(running_jobs);
    debug!("Exited");
    Ok(())
}

pub fn xsleep(n: u64, running_jobs: &mut usize) {
    if n == 0 {
        return;
    }
    let start = SystemTime::now();
    while start.elapsed().unwrap().as_secs() < n {
        wait_signal();
        if GOT_SIGCHLD.swap(false, Ordering::Relaxed) {
            // tend_children(); // TODO
        }
        if GOT_SIGUSR1.swap(false, Ordering::Relaxed) {
            orderly_termination(running_jobs);
        }
    }
    GOT_SIGALRM.store(false, Ordering::Relaxed);
}

pub fn time_till(start_sec: u64, delay: u64, now: bool) -> u64 {
    if now {
        return 0;
    }

    let job_time = start_sec + delay * 60;

    if job_time <= start_sec {
        return 0;
    }
    job_time - start_sec
}

fn xwait(pid: Pid) -> Option<i32> {
    // Check if the child process has finished, returning its exit status if it has
    match waitpid(pid, Some(WaitPidFlag::WNOHANG)) {
        Ok(WaitStatus::Exited(_, status)) => Some(status),
        Ok(WaitStatus::Signaled(_, signal, _)) => todo!(), // Some(-signal as i32),
        Ok(_) => None,                                     // Still running
        Err(err) => {
            eprintln!("waitpid() error: {}", err);
            None
        }
    }
}

fn tend_job(
    job: &mut Job,
    status: i32,
    running_jobs: &mut usize,
    spooldir: &str,
    year: i32,
    month: u32,
    day_of_month: u32,
) {
    let fd = open_timestamp_file(spooldir, &job.identifier);
    update_timestamp_file(fd, year, month, day_of_month);

    if status == 0 {
        info!("Job `{}` terminated", &job.identifier)
    } else if status > 0 {
        info!("Job `{}` terminated (exit status: {})", &job.identifier, status)
    } else {
        info!("Job `{}` terminated due to signal {}", &job.identifier, -status)
    };

    job.pid = None;

    *running_jobs -= 1;
}

fn tend_children(
    job_array: &mut [Job],
    running_jobs: &mut usize,
    spooldir: &str,
    year: i32,
    month: u32,
    day_of_month: u32,
) {
    // Handles SIGCHLD and cleans up zombie processes
    for job in job_array.iter_mut() {
        if let Some(pid) = job.pid {
            if let Some(status) = xwait(pid) {
                tend_job(job, status, running_jobs, spooldir, year, month, day_of_month);
            }
        }
    }
}

pub fn launch_job(job: Job, running_jobs: &mut usize) -> ProcessResult<'static, ()> {
    let hostname = unistd::gethostname().unwrap_or("unknown machine".into());

    // TODO: setup_env(jr);

    unsafe {
        match fork().map_err(|_| CriticalError::ForkError)? {
            ForkResult::Child => {
                // TODO: in_background = 1;
                run_job(job)?;
                return Ok(());
            }
            ForkResult::Parent { child: _ } => {
                info!("Job `{}` started", &job.identifier);
            }
        };
    }

    *running_jobs += 1;

    Ok(())
}

fn run_job(job: Job) -> ProcessResult<'static, ()> {
    if chdir("/").is_err() {
        return Err(CriticalError::NavigateRootError);
    }

    // Restore signal mask, what is this?
    // if let Some(ref old_mask) = jr.old_sigmask {
    //     if sigprocmask(SigmaskHow::SIG_SETMASK, Some(old_mask), None).is_err() {
    //         eprintln!("sigprocmask error");
    //         exit(1);
    //     }
    // }

    let Job {
        identifier, command, ..
    } = job;

    // Execute the job command
    let shell = CString::new("/bin/sh").unwrap(); // TODO: unwraps
    let arg1 = CString::new("-c").unwrap();
    let command = CString::new(command).unwrap();
    if execv(&shell, &[shell.as_c_str(), arg1.as_c_str(), command.as_c_str()]).is_err() {
        return Err(CriticalError::ProgramRunError(identifier));
    }

    Ok(())
}
