mod cli;
mod global;
mod gregor;
mod logging;
mod matchrx;
// mod readtab;

use std::{
    process,
    process::exit,
    time::{SystemTime, UNIX_EPOCH},
};

use clap::Parser;
use cli::Args;
use gregor::record_start_date;
use log::info;
// use gregor::{day_num, days_last_month, days_last_year, days_this_month, days_this_year};
// use matchrx::match_rx;
use logging::{init_file_logger, init_logger};
use nix::unistd::daemon;
use rand::{SeedableRng, rngs::SmallRng};

// TODO: unified error handling for unwraps and everything else

// TODO: check possibility of no_std + small allocator?
// For max compatibility when using libc: compile with musl, with larger binary as result

fn main() {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64; // safe to downcast

    let pid = process::id() as u64;

    let rng = SmallRng::seed_from_u64(pid + now_ms);

    let args = Args::parse();

    // TODO: figure out how to avoid duplicate anacron daemons

    if !args.no_daemon && !args.test {
        // this is using unsafe, but probably ok
        if let Ok(_childp) = daemon(true, true) {
            init_file_logger(&args.log);
        } else {
            panic!("Can't fork process!")
        };
    } else {
        init_logger();
    };

    record_start_date();

    if args.test {
        exit(0)
    }

    if args.update_only {
        // TODO: fake jobs
        exit(0)
    }

    // TODO let tab + order jobs

    // TODO: find something for the complaints

    // explain intentions

    // go over jobs and run them

    let njobs = 2; // TODO

    info!("Normal exit ({njobs} job{} run)", if njobs == 1 { "" } else { "s" });
}
