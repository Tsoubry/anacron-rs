mod cli;
mod error;
mod gregor;
mod logging;
mod mail;
mod ops;
mod scheduling;
mod tabfile;

use log::info;
use nix::unistd::daemon;

use crate::{
    cli::CliArgs,
    error::{AppResult, CriticalError, ProcessResult},
    gregor::Start,
    logging::{init_logger, set_log_in_background, set_quiet_log},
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

    if arguments.quiet {
        set_quiet_log();
    }

    reset_sigproc()?;

    if !arguments.no_daemon && !arguments.testing_only {
        daemon(true, false).map_err(|_| CriticalError::Fork)?;
        set_log_in_background();
    }

    init_logger();
    set_primary_pid();

    let start = Start::record();

    ensure_utf8_locale();

    let (tab, env_vars, complained) = parse_anacrontab(arguments.anacrontab, arguments.jobs.as_deref())?;
    ensure_spool_dir(arguments.spooldir).map_err(CriticalError::TsDir)?;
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
    let mut running_mailers: usize = 0;

    for job in &jobs {
        let till_secs = time_till(&start, job.delay, arguments.now, &job.identifier);
        if xsleep(till_secs, &jobs, &mut running_jobs, &mut running_mailers, &start)? {
            return Ok(());
        }

        if arguments.serialize && wait_jobs(&jobs, &mut running_jobs, &mut running_mailers, &start)? {
            return Ok(());
        }

        launch_job(job, &env_vars, &mut running_jobs)?;
    }

    wait_children(&jobs, &mut running_jobs, &mut running_mailers, &start)?;

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });

    Ok(())
}
