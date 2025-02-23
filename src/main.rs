mod cli;
mod global;
mod gregor;
mod logging;
mod matchrx;

use std::{
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use clap::Parser;
use cli::Args;
use gregor::record_start_date;
// use gregor::{day_num, days_last_month, days_last_year, days_this_month, days_this_year};
// use matchrx::match_rx;
use logging::init_logger;
use nix::unistd::daemon;
use rand::{SeedableRng, rngs::SmallRng};

// TODO: unified error handling for unwraps and everything else

fn main() {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64; // safe to downcast

    let pid = process::id() as u64;

    let rng = SmallRng::seed_from_u64(pid + now_ms);

    let args = Args::parse();

    if !args.no_daemon && !args.test {
        // this is using unsafe, but probably ok
        if let Ok(_childp) = daemon(true, true) {
            init_logger(&args.log);
        } else {
            panic!("Can't fork process!")
        };
    };

    record_start_date();
    
}
