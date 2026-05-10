mod cli;
mod error;
mod gregor;
mod logging;
mod ops;
mod scheduling;
mod tabfile;

use std::{
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use log::info;
use nix::unistd::daemon;
use rand::{SeedableRng as _, rngs::SmallRng};

use crate::{
    cli::CliArgs,
    error::{AppResult, CriticalError, ProcessResult},
    gregor::{get_current_seconds, record_start_date},
    logging::{init_simplelog, init_syslog},
    ops::{ensure_current_directory_save, ensure_spool_dir, ensure_utf8_locale},
    scheduling::{
        explain_intentions, fake_jobs, launch_job, set_in_background, set_primary_pid, set_signal_handling, time_till,
        wait_children, wait_jobs, xsleep,
    },
    tabfile::{parse_anacrontab, set_environment_variables},
};

fn main() -> AppResult<()> {
    run().into()
}

fn run() -> ProcessResult<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();

    let _rng = SmallRng::seed_from_u64(
        u64::from(process::id()).saturating_add(u64::try_from(now.as_nanos()).unwrap_or(u64::MIN)),
    );

    let arguments = CliArgs::parse(argv::iter())?;

    if arguments.quick_exit {
        return Ok(());
    }

    ensure_current_directory_save()?;

    // TODO: if (sigprocmask(0, NULL, &old_sigmask)) die_e("sigset error");

    if !arguments.no_daemon && !arguments.testing_only {
        println!("Moving process to the background.");
        daemon(true, true).map_err(|_| CriticalError::Fork)?;
        init_syslog();
        set_primary_pid();
        // TODO: this: if (setsid() == -1) die_e("setsid() error");
        set_in_background(true);
    } else {
        init_simplelog();
        set_primary_pid();
    }

    let (year, month, day) = record_start_date();

    ensure_utf8_locale();

    let (mut unsorted_tab, env_vars, complained) = parse_anacrontab(arguments.anacrontab, arguments.jobs.as_ref())?;
    set_environment_variables(env_vars)?;
    // TODO: I think I can simplify and only keep jobs from here onwards
    unsorted_tab.arrange_jobs(&arguments)?;
    let tab = unsorted_tab; // un-mut

    if arguments.testing_only {
        if complained {
            return Err(CriticalError::FailedTests);
        }
        return Ok(());
    }

    ensure_spool_dir(arguments.spooldir)?;

    let current_seconds = get_current_seconds();

    if arguments.update_only {
        fake_jobs(tab.jobs, arguments.spooldir, *current_seconds)?;
        return Ok(());
    }

    let njobs = tab.jobs.len();

    explain_intentions(&tab.jobs, arguments.now, arguments.serialize);

    set_signal_handling()?;

    let mut running_jobs: usize = 0;

    for job in &tab.jobs {
        let till_secs = time_till(*current_seconds, job.delay, arguments.now);
        xsleep(
            till_secs,
            &tab.jobs,
            &mut running_jobs,
            arguments.spooldir,
            year,
            month,
            day,
        )?;

        if arguments.serialize {
            wait_jobs(&tab.jobs, &mut running_jobs, arguments.spooldir, year, month, day)?;
        }

        launch_job(job, &mut running_jobs)?;
    }

    wait_children(&tab.jobs, &mut running_jobs, arguments.spooldir, year, month, day)?;

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });

    Ok(())
}
