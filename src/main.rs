mod cli;
mod gregor;
mod logging;
mod ops;
mod read_tab;
mod scheduling;
mod error;

use std::{
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::error::ProcessResult;

use clap::Parser;
use cli::Args;
use gregor::record_start_date;
use log::info;
// use gregor::{day_num, days_last_month, days_last_year, days_this_month, days_this_year};
// use matchrx::match_rx;
use logging::{init_file_logger, init_logger};
use nix::unistd::daemon;
use read_tab::parse_anacrontab;
use scheduling::fake_jobs;

// use rand::{SeedableRng, rngs::SmallRng};

// TODO: unified error handling for unwraps and everything else

// TODO: check possibility of no_std + small allocator?
// For max compatibility when using libc: compile with musl, with larger binary as result

fn main() -> ProcessResult<()> {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64; // safe to downcast

    let pid = process::id() as u64;

    // let rng = SmallRng::seed_from_u64(pid + now_ms);

    let args = Args::parse();

    // TODO: figure out how to avoid duplicate anacron daemons

    if !args.no_daemon && !args.test {
        // SAFETY: should be ok due to:
        // - single threaded up to this point
        // - no locks or other weird things
        if let Ok(_childp) = daemon(true, true) {
            init_file_logger(&args.log);
        } else {
            panic!("Can't fork process!")
        };
    } else {
        init_logger();
    };

    record_start_date();

    let path = args.anacrontab.as_deref().unwrap_or("/etc/anacrontab");

    let tab = parse_anacrontab(path).unwrap();
    // TODO: now just order jobs

    if args.test {
        return Ok(())
    }

    let spooldir = args.spooldir.as_deref().unwrap_or("/var/spool/anacron");

    if args.update_only {
        fake_jobs(&tab.jobs, spooldir);
        return Ok(())
    }

    // explain intentions

    // go over jobs and run them

    let njobs = 2; // TODO

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });

    Ok(())

}
