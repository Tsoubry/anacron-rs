use std::process;

use log::{LevelFilter, Log, Metadata, Record};
use nix::unistd;
use syslog::{BasicLogger, Facility, Formatter3164};

use crate::cli::PROGRAM_NAME;

// TODO: levelfilter from env
const LEVELFILTER: LevelFilter = LevelFilter::Debug;

struct SimpleLogger;

impl Log for SimpleLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= LEVELFILTER
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            println!("{}", record.args());
        }
    }

    fn flush(&self) {}
}

static LOGGER: SimpleLogger = SimpleLogger;

pub fn init_simplelog() {
    let _ = log::set_logger(&LOGGER)
        .map(|()| log::set_max_level(LevelFilter::Info))
        .unwrap(); // TODO: unwrap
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
        Err(e) => {
            println!("impossible to connect to syslog: {:?}", e);
            return;
        } // TODO: errors
        Ok(logger) => logger,
    };

    log::set_boxed_logger(Box::new(BasicLogger::new(logger)))
        .map(|()| log::set_max_level(LEVELFILTER))
        .unwrap(); // TODO: unwrap
}
