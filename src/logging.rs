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

// TODO: check all complain/explain in original anacron consistent with info/warn here.

// Whether to suppress INFO messages.
pub static QUIET_LOG: AtomicBool = AtomicBool::new(false);
pub static IN_BACKGROUND: AtomicBool = AtomicBool::new(false);

// Something is wrong with the Formatter3164 of Syslog, using it causes duplicates of hostname, process and pid.
// So I have to adapt it :-\
struct SyslogFormatter;

impl<T: Display> LogFormat<T> for SyslogFormatter {
    fn format<W: io::Write>(&self, w: &mut W, severity: Severity, message: T) -> SyslogResult<()> {
        write!(w, "<{}>{}", Facility::LOG_CRON as u8 | severity as u8, message).map_err(SyslogError::Write)
    }
}

struct AnacronLogger {
    logger: Arc<Mutex<Logger<LoggerBackend, SyslogFormatter>>>,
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
            let message = format!("{}", record.args()); // TODO: why? Maybe just logger.err(record.args()) and with default 3164 formatter?
            let mut syslogger = self.logger.lock().expect("Can't acquire mutex for logger!");
            match record.level() {
                Level::Error => syslogger.err(message),
                Level::Warn => syslogger.warning(message),
                Level::Info => syslogger.info(message),
                Level::Debug | Level::Trace => syslogger.debug(message),
            }
            .expect("Can't format logs");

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
    let anacron_logger = match get_syslogger() {
        // TODO: a missing/failing syslogger blocks all logging. Improve on that.
        Err(error) => {
            warn_no_logging(Box::new(error));
            return;
        }
        Ok(syslogger) => AnacronLogger {
            logger: Arc::new(Mutex::new(syslogger)),
        },
    };

    if let Err(error) = log::set_boxed_logger(Box::new(anacron_logger)).map(|()| log::set_max_level(LEVELFILTER)) {
        warn_no_logging(Box::new(error));
    }
}

pub fn set_log_in_background() {
    IN_BACKGROUND.store(true, Ordering::Relaxed);
}

pub fn set_quiet_log() {
    QUIET_LOG.store(true, Ordering::Relaxed);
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
