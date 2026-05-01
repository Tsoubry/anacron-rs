use std::{
    collections::BTreeMap,
    error,
    io::Write as _,
    process,
    sync::{Arc, Mutex},
};

use log::{Level, LevelFilter, Log, Metadata, Record};
use nix::unistd;
use syslog::{Facility, Formatter5424, Logger, LoggerBackend};

use crate::{cli::PROGRAM_NAME, scheduling::get_is_in_background};

cfg_select! {
    debug_assertions => {
        const LEVELFILTER: LevelFilter = LevelFilter::Debug;
    }
    _ => {
        const LEVELFILTER: LevelFilter = LevelFilter::Info;
    }
}

static LOGGER: SimpleLogger = SimpleLogger;

struct SimpleLogger;

impl Log for SimpleLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= LEVELFILTER
    }

    fn flush(&self) {}

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            println!("{}", record.args());
        }
    }
}

pub struct Logger5424 {
    logger: Arc<Mutex<Logger<LoggerBackend, Formatter5424>>>,
}

#[allow(
    clippy::unwrap_used,
    reason = "Deadlocks are not expected and we need unwrap on the lock since it's very difficult to error handle at this point"
)]
impl Log for Logger5424 {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level() && metadata.level() <= log::STATIC_MAX_LEVEL
    }

    fn flush(&self) {
        self.logger.lock().unwrap().backend.flush().unwrap();
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) && !get_is_in_background() {
            //FIXME: temporary patch to compile
            let msg = format!("{}", record.args());
            let btree: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
            let mut logger = self.logger.lock().unwrap();
            match record.level() {
                Level::Error => logger.err((1, btree, msg)),
                Level::Warn => logger.warning((1, btree, msg)),
                Level::Info => logger.info((1, btree, msg)),
                Level::Debug | Level::Trace => logger.debug((1, btree, msg)),
            }
            .unwrap();
        }
    }
}

pub fn init_simplelog() {
    if let Err(error) = log::set_logger(&LOGGER).map(|()| log::set_max_level(LEVELFILTER)) {
        warn_no_logging(Box::new(error));
    }
}

pub fn init_syslog() {
    let formatter = Formatter5424 {
        facility: Facility::LOG_USER,
        hostname: unistd::gethostname().ok().and_then(|name| name.into_string().ok()),
        process: PROGRAM_NAME.into(),
        pid: process::id(),
    };

    let logger = match syslog::unix(formatter) {
        Err(error) => {
            warn_no_logging(Box::new(error));
            return;
        }
        Ok(syslogger) => Logger5424 {
            logger: Arc::new(Mutex::new(syslogger)),
        },
    };

    if let Err(error) = log::set_boxed_logger(Box::new(logger)).map(|()| log::set_max_level(LEVELFILTER)) {
        warn_no_logging(Box::new(error));
    }
}

#[allow(clippy::needless_pass_by_value, reason = "False positive")]
fn warn_no_logging(error: Box<dyn error::Error>) {
    println!("Warning: no working logging functionality in place! Cause: {error}");
}
