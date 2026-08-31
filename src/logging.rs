use core::fmt::Display;
use std::{
    error, io,
    os::unix::net::UnixDatagram,
    panic,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use log::{Level, LevelFilter, Log, Metadata, Record, error};
use syslog::{Error as SyslogError, Facility, LogFormat, Logger, LoggerBackend, Result as SyslogResult, Severity};

// Note: fixed, hardcoded value for logging, based on whether it was compiled with debug or release.
cfg_select! {
    debug_assertions => {
        const LEVELFILTER: LevelFilter = LevelFilter::Debug;
    }
    _ => {
        const LEVELFILTER: LevelFilter = LevelFilter::Info;
    }
}

// Whether the logger has already been initialized
pub static LOGGER_INITIALIZED: AtomicBool = AtomicBool::new(false);

// Whether to suppress INFO messages.
static QUIET_LOG: AtomicBool = AtomicBool::new(false);
static IN_BACKGROUND: AtomicBool = AtomicBool::new(false);

// Something is wrong with the Formatter3164 of Syslog, using it causes duplicates of hostname, process and pid.
// This is a custom implementation.
struct SyslogFormatter;

impl<T: Display> LogFormat<T> for SyslogFormatter {
    fn format<W: io::Write>(&self, w: &mut W, severity: Severity, message: T) -> SyslogResult<()> {
        write!(w, "<{}>{}", Facility::LOG_CRON as u8 | severity as u8, message).map_err(SyslogError::Write)
    }
}

struct AnacronLogger {
    logger: Option<Arc<Mutex<Logger<LoggerBackend, SyslogFormatter>>>>,
}

#[allow(
    clippy::expect_used,
    reason = "Deadlocks are not expected and we unwrap since it's very difficult to fix things at this point."
)]
impl Log for AnacronLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    // for LoggerBackend::Unix, flushing doesn't do anything, so might as well skip it.
    fn flush(&self) {}

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            if let Some(logger) = &self.logger {
                let mut syslogger = logger.lock().expect("Can't acquire mutex for logger!");
                match record.level() {
                    Level::Error => syslogger.err(record.args()),
                    Level::Warn => syslogger.warning(record.args()),
                    Level::Info => syslogger.info(record.args()),
                    Level::Debug | Level::Trace => syslogger.debug(record.args()),
                }
                .expect("Can't format logs");
            }

            // Foreground logging
            if !IN_BACKGROUND.load(Ordering::Relaxed) {
                match record.level() {
                    Level::Error => eprintln!("{}", record.args()),
                    Level::Info | Level::Debug | Level::Trace if QUIET_LOG.load(Ordering::Relaxed) => (),
                    Level::Warn | Level::Info | Level::Debug | Level::Trace => println!("{}", record.args()),
                }
            }
        }
    }
}

pub fn init_logger() {
    let syslogger = match get_syslogger() {
        Err(error) => {
            warn_no_logging(Box::new(error), true);
            None
        }
        Ok(syslogger) => Some(syslogger),
    };

    let anacron_logger = AnacronLogger {
        logger: syslogger.map(Mutex::new).map(Arc::new),
    };

    if let Err(error) = log::set_boxed_logger(Box::new(anacron_logger)).map(|()| log::set_max_level(LEVELFILTER)) {
        warn_no_logging(Box::new(error), false);
    }

    LOGGER_INITIALIZED.store(true, Ordering::Relaxed);

    // This is so panics are also logged in the syslog.
    panic::set_hook(Box::new(|info| {
        error!("{info}");
    }));
}

pub fn set_log_in_background() {
    IN_BACKGROUND.store(true, Ordering::Relaxed);
}

// Mirrors the original anacron resetting `in_background` to 0 right after redirecting a job's
// stdout/stderr to its mail buffer, so that any subsequent error is also written to that buffer
// (and thus mailed to the user) instead of only going to syslog.
pub fn unset_log_in_background() {
    IN_BACKGROUND.store(false, Ordering::Relaxed);
}

pub fn set_quiet_log() {
    QUIET_LOG.store(true, Ordering::Relaxed);
}

#[allow(clippy::needless_pass_by_value, reason = "False positive.")]
fn warn_no_logging(error: Box<dyn error::Error>, is_syslog: bool) {
    let log_type = if is_syslog { "syslog" } else { "general logging" };
    println!("Warning: no working {log_type} in place! Cause: {error}");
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
