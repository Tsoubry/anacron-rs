use syslog::{Facility, Formatter3164, Severity};

#[derive(Debug)]
pub struct Logger {
    program_name: String,
    quiet: bool,
    in_background: bool,
    complaints: u32,
}

impl Logger {
    pub fn new(program_name: String, quiet: bool) -> Self {
        Self {
            program_name,
            quiet,
            in_background: false,
            complaints: 0,
        }
    }

    pub fn set_in_background(&mut self, in_background: bool) {
        self.in_background = in_background;
    }

    pub fn explain(&self, msg: &str) {
        self.log_to_syslog(Severity::LOG_NOTICE, msg);
        if !self.in_background && !self.quiet {
            eprintln!("{msg}");
        }
    }

    pub fn complain(&mut self, msg: &str) {
        self.log_to_syslog(Severity::LOG_ERR, msg);
        if !self.in_background {
            eprintln!("{}: {msg}", self.program_name);
        }
        self.complaints = self.complaints.saturating_add(1);
    }

    pub fn complaints(&self) -> u32 {
        self.complaints
    }

    fn log_to_syslog(&self, severity: Severity, msg: &str) {
        let formatter = Formatter3164 {
            facility: Facility::LOG_CRON,
            hostname: None,
            process: self.program_name.clone(),
            pid: std::process::id(),
        };

        if let Ok(mut writer) = syslog::unix(formatter) {
            let _ = match severity {
                Severity::LOG_NOTICE => writer.notice(msg),
                Severity::LOG_ERR => writer.err(msg),
                _ => writer.info(msg),
            };
        }
    }
}
