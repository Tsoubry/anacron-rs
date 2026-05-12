mod cli;
mod error;
mod gregor;
mod logging;
mod ops;
mod scheduling;
mod tabfile;

use log::info;
use nix::unistd::{daemon, setsid};

use crate::{
    cli::CliArgs,
    error::{AppResult, CriticalError, ProcessResult},
    gregor::{get_current_seconds, record_start_date},
    logging::{init_simplelog, init_syslog},
    ops::{ensure_current_directory_save, ensure_spool_dir, ensure_utf8_locale, seed_rng},
    scheduling::{
        explain_intentions, fake_jobs, launch_job, reset_sigproc, set_primary_pid, set_signal_handling, time_till,
        wait_children, wait_jobs, xsleep,
    },
    tabfile::{parse_anacrontab, set_environment_variables},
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

    ensure_current_directory_save()?;

    reset_sigproc()?;

    if !arguments.no_daemon && !arguments.testing_only {
        println!("Moving process to the background.");
        daemon(true, true).map_err(|_| CriticalError::Fork)?;
        init_syslog();
        set_primary_pid();
        let _ = setsid().map_err(|_| CriticalError::SetSid)?;
    } else {
        init_simplelog();
        set_primary_pid();
    }

    let (year, month, day) = record_start_date();

    ensure_utf8_locale();

    let (unsorted_tab, env_vars, complained) = parse_anacrontab(arguments.anacrontab, arguments.jobs.as_ref())?;
    set_environment_variables(env_vars)?;
    let jobs = unsorted_tab.arrange_jobs(&arguments)?;

    if arguments.testing_only {
        if complained {
            // warning logs are already emitted
            return Err(CriticalError::FailedTests);
        }
        return Ok(());
    }

    ensure_spool_dir(arguments.spooldir)?;

    let current_seconds = get_current_seconds();

    if arguments.update_only {
        fake_jobs(jobs, arguments.spooldir, *current_seconds)?;
        return Ok(());
    }

    let njobs = jobs.len();

    explain_intentions(&jobs, arguments.now, arguments.serialize);

    set_signal_handling()?;

    let mut running_jobs: usize = 0;

    for job in &jobs {
        let till_secs = time_till(*current_seconds, job.delay, arguments.now, &job.identifier);
        if xsleep(
            till_secs,
            &jobs,
            &mut running_jobs,
            arguments.spooldir,
            year,
            month,
            day,
        )? {
            return Ok(());
        }

        if arguments.serialize && wait_jobs(&jobs, &mut running_jobs, arguments.spooldir, year, month, day)? {
            return Ok(());
        }

        launch_job(job, &mut running_jobs)?;
    }

    wait_children(&jobs, &mut running_jobs, arguments.spooldir, year, month, day)?;

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });

    Ok(())
}
