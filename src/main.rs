#![expect(dead_code, reason = "still WIP")]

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
use logging::{init_simplelog, init_syslog};
use nix::unistd::daemon;
use rand::{SeedableRng as _, rngs::SmallRng};

use crate::{
    cli::CliArgs,
    error::{AppResult, CriticalError, ProcessResult},
    gregor::{get_current_seconds, record_start_date},
    ops::{ensure_current_directory_save, ensure_spool_dir, ensure_utf8_locale},
    scheduling::{
        explain_intentations, fake_jobs, launch_job, set_in_background, set_primary_pid, set_signal_handling,
        time_till, wait_children, xsleep,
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

    if !arguments.no_daemon && !arguments.testing_only {
        if cfg!(debug_assertions) {
            println!("Moving process to the background.");
        }
        daemon(true, true).map_err(|_| CriticalError::Fork)?;
        init_syslog();
        set_primary_pid();
        // TODO: this: if (setsid() == -1) die_e("setsid() error");
        set_in_background(true);
    } else {
        init_simplelog();
        set_primary_pid();
    }

    record_start_date();

    ensure_utf8_locale();

    let (mut tab, env_vars, complained) = parse_anacrontab(arguments.anacrontab, arguments.jobs.as_ref())?;
    set_environment_variables(env_vars)?;
    tab.arrange_jobs(&arguments)?;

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

    if njobs > 0 {
        // FIXME: is this only for when positional job arguments are shown? Or always, including "*" (equal to no
        // positionals added)?
        explain_intentations(&tab.jobs, arguments.now, arguments.serialize);
    }

    set_signal_handling()?;

    let mut running_jobs: usize = 0;

    // TODO: everything needs to be redesigned, tend_children problem and mutable in nested loops with weird references.

    for job in tab.jobs {
        xsleep(time_till(*current_seconds, job.delay, arguments.now), &mut running_jobs)?;

        if arguments.serialize {
            // TODO wait_jobs()
        }

        launch_job(job, &mut running_jobs)?;
    }

    wait_children(&mut running_jobs)?;

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });

    Ok(())
}
