mod global;
mod gregor;
mod lock;
mod log;
mod readtab;
mod runjob;

use std::env;
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use chrono::{Datelike, Local};
use nix::unistd::daemon;

use crate::global::{ANACRON_SPOOL_DIR_DEFAULT, ANACRONTAB_DEFAULT, FAILURE_EXIT, Opts, State};
use crate::gregor::day_num;
use crate::lock::fake_job;
use crate::log::Logger;
use crate::readtab::{arrange_jobs, read_tab};
use crate::runjob::{launch_job, setup_signal_handling, tend_children, wait_signal};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("anacron: {err}");
            ExitCode::from(FAILURE_EXIT)
        }
    }
}

fn run() -> Result<()> {
    let args = env::args_os().collect::<Vec<_>>();
    let program_name = program_name_from_args(&args);
    let opts = match parse_opts(args, &program_name)? {
        ParseOutcome::Run(opts) => opts,
        ParseOutcome::ExitSuccess => return Ok(()),
    };

    let now = Local::now();
    let start_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock before UNIX_EPOCH")?
        .as_secs() as i64;
    let day_now = day_num(now.year(), now.month() as i32, now.day() as i32)
        .ok_or_else(|| anyhow!("Invalid date (this is really embarrassing)"))?;

    let mut logger = Logger::new(program_name, opts.quiet);

    let original_cwd = env::current_dir().context("Can't save current directory")?;
    env::set_current_dir(&opts.spooldir)
        .with_context(|| format!("Can't chdir to {}", opts.spooldir))?;

    if !opts.no_daemon && !opts.testing_only {
        daemon(true, false).context("failed to daemonize")?;
        logger.set_in_background(true);
    }

    let old_sigmask = setup_signal_handling()?;

    let mut state = State {
        logger,
        opts,
        start_sec,
        day_now,
        year: now.year(),
        month: now.month() as i32,
        day_of_month: now.day() as i32,
        range_start: -1,
        range_stop: -1,
        preferred_hour: -1,
        random_delay: 0,
        envs: Vec::new(),
        jobs: Vec::new(),
        arranged_jobs: Vec::new(),
        running_jobs: 0,
        old_sigmask,
    };

    if !state.opts.update_only && !state.opts.testing_only {
        state.logger.explain(&format!(
            "Anacron started on {:04}-{:02}-{:02}",
            state.year, state.month, state.day_of_month
        ));
    }

    read_tab(&mut state, &original_cwd)?;
    arrange_jobs(&mut state)?;

    if state.opts.testing_only {
        if state.logger.complaints() > 0 {
            return Err(anyhow!(
                "anacrontab has {} complaint(s)",
                state.logger.complaints()
            ));
        }
        return Ok(());
    }

    if state.opts.update_only {
        for pos in 0..state.arranged_jobs.len() {
            let idx = state.arranged_jobs[pos];
            fake_job(&mut state, idx)?;
            state.logger.explain(&format!(
                "Updated timestamp for job `{}` to {:04}-{:02}-{:02}",
                state.jobs[idx].ident, state.year, state.month, state.day_of_month
            ));
        }
        return Ok(());
    }

    explain_intentions(&state);
    execute_jobs(&mut state)
}

fn execute_jobs(state: &mut State) -> Result<()> {
    for pos in 0..state.arranged_jobs.len() {
        let idx = state.arranged_jobs[pos];
        xsleep(state, time_till(state, idx))?;
        if state.opts.serialize {
            wait_jobs(state)?;
        }
        launch_job(state, idx)?;
    }

    wait_children(state)?;
    let n = state.arranged_jobs.len();
    state.logger.explain(&format!(
        "Normal exit ({n} job{} run)",
        if n == 1 { "" } else { "s" }
    ));
    Ok(())
}

fn explain_intentions(state: &State) {
    for idx in &state.arranged_jobs {
        let job = &state.jobs[*idx];
        if state.opts.now {
            state
                .logger
                .explain(&format!("Will run job `{}`", job.ident));
        } else {
            state.logger.explain(&format!(
                "Will run job `{}` in {} min.",
                job.ident, job.delay
            ));
        }
    }

    if state.opts.serialize && !state.arranged_jobs.is_empty() {
        state.logger.explain("Jobs will be executed sequentially");
    }
}

fn wait_jobs(state: &mut State) -> Result<()> {
    while state.running_jobs > 0 {
        handle_signal(state, wait_signal()?)?;
    }
    Ok(())
}

fn wait_children(state: &mut State) -> Result<()> {
    while state.running_jobs > 0 {
        handle_signal(state, wait_signal()?)?;
    }
    Ok(())
}

fn xsleep(state: &mut State, seconds: u64) -> Result<()> {
    if seconds == 0 {
        return Ok(());
    }

    // SAFETY: libc alarm is safe for process-wide timer usage.
    unsafe {
        libc::alarm(seconds.min(u64::from(u32::MAX)) as u32);
    }

    loop {
        let sig = wait_signal()?;
        if sig == nix::sys::signal::Signal::SIGALRM {
            break;
        }
        handle_signal(state, sig)?;
    }

    Ok(())
}

fn handle_signal(state: &mut State, signal: nix::sys::signal::Signal) -> Result<()> {
    match signal {
        nix::sys::signal::Signal::SIGCHLD => tend_children(state),
        nix::sys::signal::Signal::SIGUSR1 => {
            state.logger.explain("Received SIGUSR1");
            wait_children(state)
        }
        nix::sys::signal::Signal::SIGALRM => Ok(()),
        _ => Ok(()),
    }
}

fn time_till(state: &State, idx: usize) -> u64 {
    if state.opts.now {
        return 0;
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    let target = state.start_sec + i64::from(state.jobs[idx].delay) * 60;
    if target <= now {
        return 0;
    }

    let delta = target - now;
    if delta > 24 * 3600 {
        state.logger.explain(&format!(
            "System time manipulation detected, job `{}` will run immediately",
            state.jobs[idx].ident
        ));
        0
    } else {
        delta as u64
    }
}

enum ParseOutcome {
    Run(Opts),
    ExitSuccess,
}

fn parse_opts(args: Vec<OsString>, program_name: &str) -> Result<ParseOutcome> {
    let mut serialize = false;
    let mut force = false;
    let mut update_only = false;
    let mut now = false;
    let mut no_daemon = false;
    let mut quiet = false;
    let mut testing_only = false;
    let mut anacrontab = None::<String>;
    let mut spooldir = None::<String>;
    let mut i = 1_usize;
    let mut job_args = Vec::new();

    while i < args.len() {
        let arg = args[i]
            .to_str()
            .ok_or_else(|| anyhow!("{program_name}: invalid utf-8 argument"))?;

        if arg == "--" {
            i += 1;
            break;
        }

        if !arg.starts_with('-') || arg == "-" {
            break;
        }

        let mut chars = arg[1..].chars().peekable();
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
                    return Ok(ParseOutcome::ExitSuccess);
                }
                'h' => {
                    print_usage(program_name);
                    return Ok(ParseOutcome::ExitSuccess);
                }
                't' | 'S' => {
                    let attached = chars.collect::<String>();
                    let value = if attached.is_empty() {
                        i += 1;
                        let next = args.get(i).ok_or_else(|| {
                            anyhow!("{program_name}: option -{opt} requires an argument")
                        })?;
                        next.to_str()
                            .ok_or_else(|| anyhow!("{program_name}: invalid utf-8 argument"))?
                            .to_string()
                    } else {
                        attached
                    };

                    if opt == 't' {
                        anacrontab = Some(value);
                    } else {
                        spooldir = Some(value);
                    }
                    break;
                }
                _ => {
                    return Err(anyhow!(
                        "{program_name}: invalid option: {opt}\ntype: `{program_name} -h` for more information"
                    ));
                }
            }
        }

        i += 1;
    }

    while i < args.len() {
        let arg = args[i]
            .to_str()
            .ok_or_else(|| anyhow!("{program_name}: invalid utf-8 job argument"))?;
        job_args.push(arg.to_string());
        i += 1;
    }

    if job_args.is_empty() {
        job_args.push("*".to_string());
    }

    Ok(ParseOutcome::Run(Opts {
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
    }))
}

fn program_name_from_args(args: &[OsString]) -> String {
    args.first()
        .and_then(|s| s.to_str())
        .and_then(|s| Path::new(s).file_name().and_then(|n| n.to_str()))
        .map_or_else(|| "anacron".to_string(), str::to_string)
}

fn print_version() {
    println!(
        "Anacron from project anacron-rs\nCopyright (C) 1998  Itai Tzur <itzur@actcom.co.il>\nCopyright (C) 1999  Sean 'Shaleh' Perry <shaleh@debian.org>\nCopyright (C) 2004  Pascal Hakim <pasc@redellipse.net>"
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
