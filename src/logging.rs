use std::{
    error, io,
    os::unix::net::UnixDatagram,
    process,
    sync::{Arc, Mutex},
};

use log::{Level, LevelFilter, Log, Metadata, Record};
use nix::unistd;
use syslog::{Facility, Formatter3164, Logger, LoggerBackend};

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

pub struct Logger3164 {
    logger: Arc<Mutex<Logger<LoggerBackend, Formatter3164>>>,
}

#[allow(
    clippy::expect_used,
    reason = "Deadlocks are not expected and we need expect on the lock since it's very difficult to error handle at this point"
)]
impl Log for Logger3164 {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level() && metadata.level() <= log::STATIC_MAX_LEVEL
    }

    // for LoggerBackend::Unix, flushing doesn't do anything, so might as well skip it.
    fn flush(&self) {}

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) && !get_is_in_background() {
            let message = format!("{}", record.args());
            let mut logger = self.logger.lock().expect("Can't acquire mutex for logger!");
            match record.level() {
                Level::Error => logger.err(message),
                Level::Warn => logger.warning(message),
                Level::Info => logger.info(message),
                Level::Debug | Level::Trace => logger.debug(message),
            }
            .expect("Can't format logs");
        }
    }
}

pub fn init_simplelog() {
    if let Err(error) = log::set_logger(&LOGGER).map(|()| log::set_max_level(LEVELFILTER)) {
        warn_no_logging(Box::new(error));
    }
}

pub fn init_syslog() {
    let formatter = Formatter3164 {
        facility: Facility::LOG_USER,
        hostname: unistd::gethostname().ok().and_then(|name| name.into_string().ok()),
        process: PROGRAM_NAME.into(),
        pid: process::id(),
    };

    let logger = match get_syslogger(formatter) {
        Err(error) => {
            warn_no_logging(Box::new(error));
            return;
        }
        Ok(syslogger) => Logger3164 {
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

fn get_syslogger(formatter: Formatter3164) -> io::Result<Logger<LoggerBackend, Formatter3164>> {
    let sock = UnixDatagram::unbound()?;
    sock.connect("/dev/log")?;

    let logger = Logger {
        formatter,
        backend: LoggerBackend::Unix(sock),
    };

    Ok(logger)
}
