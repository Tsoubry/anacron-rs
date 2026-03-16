mod cli;
mod error;
mod gregor;
mod logging;
mod ops;
mod scheduling;
mod tabfile;

use std::{
    process,
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use cli::CliArgs;
use gregor::record_start_date;
use log::{debug, info};
use logging::{init_simplelog, init_syslog};
use nix::unistd::daemon;
use rand::{SeedableRng, rngs::SmallRng};

use crate::{
    error::{CriticalError, ProcessResult},
    scheduling::{explain_intentations, fake_jobs, launch_job, set_signal_handling, time_till, wait_children, xsleep},
    tabfile::parse_anacrontab,
};

pub static START_SECONDS: OnceLock<u64> = OnceLock::new();
pub static DAY_NOW: OnceLock<i32> = OnceLock::new();

// TODO: check possibility of using small allocator?

fn main() -> ProcessResult<'static, ()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();

    // TODO: all wrong timing, should be later and with record_start_date
    let now_seconds = now.as_secs();
    let now_days = (now_seconds / (24 * 60 * 60)) as i32; // safe downcast

    std::thread::spawn(move || {
        START_SECONDS
            .set(now_seconds)
            .expect("Can't set seconds, this should never happen!");

        DAY_NOW
            .set(now_days)
            .expect("Can't set days, this should never happen!");
    })
    .join()
    .map_err(|_| CriticalError::ThreadError)?;

    let pid = process::id();

    let rng = SmallRng::seed_from_u64(pid as u64 + (now.as_millis() as u64)); // safe to downcast

    let arguments = CliArgs::parse(argv::iter())?;

    if arguments.quick_exit {
        return Ok(());
    }

    // TODO: figure out how to avoid duplicate anacron **daemons** (not anacron processes).
    // There should be a lock on the jobruns (at timestamp level), see lock_file.
    // But I'm not sure this avoids all problems.

    if !arguments.no_daemon && !arguments.testing_only {
        debug!("Moving process to the background.");
        init_syslog();
        // SAFETY: should be ok due to:
        // - single threaded up to this point
        // - no locks or other weird things
        daemon(true, true).map_err(|_| CriticalError::ForkError)?;
    } else {
        init_simplelog(); // TODO: "normal" logger
    };

    let current_seconds = record_start_date();

    let mut tab = parse_anacrontab(&arguments.anacrontab, &arguments.jobs)?;
    tab.arrange_jobs(&arguments);

    // TODO: jobs are now modified, check if no issues because of that later on

    if arguments.testing_only {
        return Ok(());
    }

    if arguments.update_only {
        fake_jobs(&tab.jobs, &arguments.spooldir, current_seconds);
        return Ok(());
    }

    let njobs = tab.jobs.len();

    if njobs > 0 {
        // FIXME: is this only for when positional job arguments are shown? Or always, including "*" (equal to no
        // positionals added)?
        explain_intentations(&tab.jobs, arguments.now, arguments.serialize);
    }

    set_signal_handling();

    let mut running_jobs: usize = 0;

    // TODO: everything needs to be redesigned, tend_children problem and mutable in nested loops with weird references.

    tab.jobs.into_iter().for_each(|job| {
        xsleep(
            time_till(current_seconds, job.delay as u64, arguments.now),
            &mut running_jobs,
        );

        if arguments.serialize {
            // TODO wait_jobs()
        };

        launch_job(job, &mut running_jobs); // TODO: result handling
    });

    wait_children(&mut running_jobs);

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });

    Ok(())
}
