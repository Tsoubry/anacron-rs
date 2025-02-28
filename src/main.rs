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

use clap::Parser;
use cli::Args;
use gregor::record_start_date;
use log::{debug, info};
use logging::{init_file_logger, init_logger};
use nix::unistd::daemon;
use rand::{SeedableRng, rngs::SmallRng};
use read_tab::parse_anacrontab;
use scheduling::fake_jobs;

use crate::error::{CriticalError, ProcessResult};

// TODO: unified error handling for unwraps and everything else

// TODO: check possibility of no_std + small allocator?
// For max compatibility when using libc: compile with musl, with larger binary as result

fn main() -> ProcessResult<()> {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64; // safe to downcast

    let pid = process::id() as u64;

    let rng = SmallRng::seed_from_u64(pid + now_ms);

    let args = Args::parse();

    // TODO: figure out how to avoid duplicate anacron daemons

    if !args.no_daemon && !args.test {
        debug!("Moving process to the background.");
        // SAFETY: should be ok due to:
        // - single threaded up to this point
        // - no locks or other weird things
        daemon(true, true)
            .map_err(|_| CriticalError::ForkError)?;
    } else {
        init_logger();
    };

    record_start_date();

    let path = args.anacrontab.as_deref().unwrap_or("/etc/anacrontab");

    let tab = parse_anacrontab(path).unwrap();
    // TODO: now just order jobs

    if args.test {
        return Ok(());
    }

    let spooldir = args.spooldir.as_deref().unwrap_or("/var/spool/anacron"); // TODO: ensure directory exists

    if args.update_only {
        fake_jobs(&tab.jobs, spooldir);
        return Ok(());
    }

    // explain intentions

    // go over jobs and run them

    let njobs = 2; // TODO

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });

    Ok(())
}
