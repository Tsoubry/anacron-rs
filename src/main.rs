mod cli;
mod error;
mod gregor;
mod logging;
mod ops;
mod read_tab;
mod scheduling;

use std::{
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use cli::CliArgs;
use gregor::record_start_date;
use log::{debug, info};
use logging::{init_simplelog, init_syslog};
use nix::unistd::daemon;
use rand::{SeedableRng, rngs::SmallRng};
use read_tab::parse_anacrontab;
use scheduling::{fake_jobs, explain_intentations, set_signal_handling, wait_children, launch_job, xsleep, time_till};

use crate::error::{CriticalError, ProcessResult};

// TODO: check possibility of no_std + small allocator?
// For max compatibility when using libc: compile with musl, with larger binary as result

fn main() -> ProcessResult<'static, ()> {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64; // safe to downcast

    let pid = process::id() as u64;

    let rng = SmallRng::seed_from_u64(pid + now_ms);

    let arguments = CliArgs::parse(argv::iter())?;

    if arguments.quick_exit {
        return Ok(());
    }

    // TODO: figure out how to avoid duplicate anacron daemons

    if !arguments.no_daemon && !arguments.test {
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

    let tab = parse_anacrontab(&arguments.anacrontab)?;
    // TODO: now just order jobs

    if arguments.test {
        return Ok(());
    }

    if arguments.update_only {
        fake_jobs(&tab.jobs, &arguments.spooldir, current_seconds);
        return Ok(());
    }

    let njobs = tab.jobs.len();

    if njobs > 0 {
        explain_intentations(&tab.jobs, arguments.now, arguments.serialize);
    }

    set_signal_handling();

    tab.jobs.into_iter().for_each(|job| {
        xsleep(time_till(current_seconds, job.delay as u64, arguments.now));
        launch_job(job);
    });

    wait_children();

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });

    Ok(())
}
