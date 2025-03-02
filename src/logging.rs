use std::process;
use nix::unistd;

use syslog::{Facility, Formatter3164 , BasicLogger};
use log::LevelFilter;
use simplelog::{SimpleLogger, Config};

use crate::cli::PROGRAM_NAME;

// TODO: levelfilter from env
const LEVELFILTER: LevelFilter = LevelFilter::Debug;

pub fn init_logger() {
    let _ = SimpleLogger::init(LEVELFILTER, Config::default());
}


pub fn init_syslog() {

    // Couldn't get the Formatter5424 to work
    let formatter = Formatter3164 {
        facility: Facility::LOG_USER,
        hostname: unistd::gethostname().ok().and_then(|name| name.into_string().ok()),
        process: PROGRAM_NAME.into(),
        pid: process::id(),
    };

    let logger = match syslog::unix(formatter) {
        Err(e) => { println!("impossible to connect to syslog: {:?}", e); return; }, // TODO: errors
        Ok(logger) => logger,
    };

    log::set_boxed_logger(Box::new(BasicLogger::new(logger)))
        .map(|()| log::set_max_level(LEVELFILTER)).unwrap(); // TODO: unwrap

}
