mod cli;
mod error;
mod gregor;
mod logging;
mod ops;
mod scheduling;
mod tabfile;

use log::info;
use nix::unistd::daemon;

use crate::{
    cli::CliArgs,
    error::{AppResult, CriticalError, ProcessResult},
    gregor::Start,
    logging::{init_simplelog, init_syslog},
    ops::{ensure_spool_dir, ensure_utf8_locale, seed_rng},
    scheduling::{
        explain_intentions, fake_jobs, launch_job, reset_sigproc, set_primary_pid, set_signal_handling, time_till,
        wait_children, wait_jobs, xsleep,
    },
    tabfile::parse_anacrontab,
};

fn main() -> AppResult {
    run().into()
}

fn run() -> ProcessResult<()> {
    seed_rng();

    let arguments = CliArgs::parse(argv::iter())?;

    if arguments.quick_exit {
        return Ok(());
    }

    reset_sigproc()?;

    if !arguments.no_daemon && !arguments.testing_only {
        daemon(true, false).map_err(|_| CriticalError::Fork)?;
        init_syslog();
        set_primary_pid();
    } else {
        // TODO: if no daemon selected it prints the job logs as well
        // the original anacron printed those logs to syslog
        // This is because there is no daemonize that changed the stdout to /dev/null and no syslog functionality
        init_simplelog();
        set_primary_pid();
    }

    let start = Start::record();

    ensure_utf8_locale();

    let (tab, env_vars, complained) = parse_anacrontab(arguments.anacrontab, arguments.jobs.as_deref())?;
    ensure_spool_dir(arguments.spooldir)?;
    let jobs = tab.arrange_jobs(&arguments, &start)?;

    if arguments.testing_only {
        if complained {
            // warning logs are already emitted
            return Err(CriticalError::FailedTests);
        }
        return Ok(());
    }

    if arguments.update_only {
        fake_jobs(jobs, &start)?;
        return Ok(());
    }

    let njobs = jobs.len();

    explain_intentions(&jobs, arguments.now, arguments.serialize);

    set_signal_handling()?;

    let mut running_jobs: usize = 0;

    for job in &jobs {
        let till_secs = time_till(&start, job.delay, arguments.now, &job.identifier);
        if xsleep(till_secs, &jobs, &mut running_jobs, &start)? {
            return Ok(());
        }

        if arguments.serialize && wait_jobs(&jobs, &mut running_jobs, &start)? {
            return Ok(());
        }

        launch_job(job, &env_vars, &mut running_jobs)?;
    }

    wait_children(&jobs, &mut running_jobs, &start)?;

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });

    Ok(())
}
