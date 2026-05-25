use core::fmt::Display;
use std::{
    error, io,
    os::unix::net::UnixDatagram,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use log::{Level, LevelFilter, Log, Metadata, Record};
use syslog::{Error as SyslogError, Facility, LogFormat, Logger, LoggerBackend, Result as SyslogResult, Severity};

// TODO: refactor entirely
// always syslog things.
// single logger only
// print to terminal after syslogger, depending on no_daemon/in_background/...

// requirements:
// print foreground (in_background)?
// quiet?
// complain vs explain

// Note: I choose to have a fixed, hardcoded value for my logging,
// based on whether it was compiled with debug or release.
cfg_select! {
    debug_assertions => {
        const LEVELFILTER: LevelFilter = LevelFilter::Debug;
    }
    _ => {
        const LEVELFILTER: LevelFilter = LevelFilter::Info;
    }
}

pub static LOG_ENABLED: AtomicBool = AtomicBool::new(true);

static LOGGER: SimpleLogger = SimpleLogger;

struct SimpleLogger;

impl Log for SimpleLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level() && LOG_ENABLED.load(Ordering::Relaxed)
    }

    fn flush(&self) {}

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            if record.level() == Level::Error {
                eprintln!("{}", record.args());
            } else {
                println!("{}", record.args());
            }
        }
    }
}

// Something is wrong with the Formatter3164 of Syslog, using it causes duplicates of hostname, process and pid.
// So I have to adapt it :-\
struct SyslogFormatter;

impl<T: Display> LogFormat<T> for SyslogFormatter {
    // TODO: is severity correct? We use white color for informational, original uses blue.
    fn format<W: io::Write>(&self, w: &mut W, severity: Severity, message: T) -> SyslogResult<()> {
        write!(w, "<{}>{}", Facility::LOG_CRON as u8 | severity as u8, message).map_err(SyslogError::Write)
    }
}

struct Logger3164 {
    logger: Arc<Mutex<Logger<LoggerBackend, SyslogFormatter>>>,
}

#[allow(
    clippy::expect_used,
    reason = "Deadlocks are not expected and we unwrap since it's very difficult to fix things at this point."
)]
impl Log for Logger3164 {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level() && LOG_ENABLED.load(Ordering::Relaxed)
    }

    // for LoggerBackend::Unix, flushing doesn't do anything, so might as well skip it.
    fn flush(&self) {}

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            let message = format!("{}", record.args()); // TODO: why? Maybe just logger.err(record.args()) and with default 3164 formatter?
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
    let logger = match get_syslogger() {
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

pub fn disable_log() {
    LOG_ENABLED.store(false, Ordering::Relaxed);
}

#[allow(clippy::needless_pass_by_value, reason = "False positive.")]
fn warn_no_logging(error: Box<dyn error::Error>) {
    println!("Warning: no working logging functionality in place! Cause: {error}");
}

fn get_syslogger() -> io::Result<Logger<LoggerBackend, SyslogFormatter>> {
    let sock = UnixDatagram::unbound()?;
    sock.connect("/dev/log")?;

    let logger = Logger {
        formatter: SyslogFormatter,
        backend: LoggerBackend::Unix(sock),
    };

    Ok(logger)
}
