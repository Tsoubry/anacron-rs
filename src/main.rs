mod gregor;
mod matchrx;
mod global;
mod cli;
mod log;

use cli::Args;
use clap::Parser;

use gregor::{day_num, days_last_month, days_last_year, days_this_month, days_this_year};
use matchrx::match_rx;
use log::init_logger;

use rand::SeedableRng;
use rand::rngs::SmallRng;

use std::time::{SystemTime, UNIX_EPOCH, Duration};
use std::process;
use std::thread::sleep;

use nix::unistd::daemon;


fn main() {

    let now_ms = SystemTime::now().duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64; // safe to downcast

    let pid = process::id() as u64;

    let rng = SmallRng::seed_from_u64(pid + now_ms);

    let args = Args::parse();

    if !args.no_daemon && !args.test {
        if let Ok(_childp) = daemon(true, true) { // this is using unsafe, but probably ok

        } else {
            panic!("Can't fork process!")
        }; 
    };

}
