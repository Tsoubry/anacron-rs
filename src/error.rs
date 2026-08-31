use std::{
    error, fmt, io, process,
    process::{ExitCode, Termination},
    rc::Rc,
    sync::atomic::Ordering,
};

use log::error;
use nix::errno::Errno;

use crate::{logging::LOGGER_INITIALIZED, scheduling::get_primary_pid};

pub type ProcessResult<T> = Result<T, CriticalError>;

#[derive(Debug)]
pub enum CriticalError {
    Arg(Rc<str>),
    ArgParse,
    Command(Rc<str>),
    Dup2,
    EnvVarGet,
    ExeclRun,
    FailedTests,
    Fcntl,
    Fork,
    GetFileDescriptor(Rc<str>),
    Lseek,
    MailAddress,
    MailHeaderWrite,
    MailTempFile(Rc<str>),
    NavigateRoot,
    SetEnv,
    SigAction,
    SigProcMask,
    SigSet,
    TabFile(Rc<str>),
    TimestampParse(i64),
    TsDir(io::Error),
    TsFileChown(Rc<str>),
    TsFileCloseOnExec(Rc<str>, Errno),
    TsFileOpen(Rc<str>),
    TsFilePermissions(Rc<str>, io::Error),
    TsFileRead(Rc<str>, io::Error),
    TsFileUpdate(Rc<str>),
    Username,
    WaitPid(Errno),
}

impl fmt::Display for CriticalError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Arg(opt) => {
                write!(
                    f,
                    "anacron: invalid option: {opt}\ntype: `anacron -h` for more information"
                )
            }
            Self::ArgParse => write!(f, "argument parsing error"),
            Self::Command(cmd) => write!(f, "invalid command: {cmd}"),
            Self::Dup2 => write!(f, "dup2() error"),
            Self::EnvVarGet => write!(
                f,
                "An error occurred when trying to get environment variable. This should never happen!"
            ),
            Self::ExeclRun => write!(f, "execl() error"),
            Self::FailedTests => write!(f, "Testing failed!"),
            Self::Fcntl => write!(f, "fcntl() error"),
            Self::Fork => write!(f, "can't fork process!"),
            Self::GetFileDescriptor(ident) => write!(
                f,
                "Can't get file descriptor for job: `{ident}`. This should never happen!"
            ),
            Self::Lseek => write!(f, "lseek() error"),
            Self::MailAddress => write!(f, "Invalid mail address (contains a null byte)"),
            Self::MailHeaderWrite => write!(f, "Can't write mail header to temporary file"),
            Self::MailTempFile(reason) => write!(f, "Can't set up temporary file for mail output: {reason}"),
            Self::NavigateRoot => write!(f, "Can't navigate to '/'!"),
            Self::SetEnv => write!(f, "Can't set the environment"),
            Self::SigAction => write!(f, "sigaction error"),
            Self::SigProcMask => write!(f, "sigprocmask error"),
            Self::SigSet => write!(f, "sigset error"),
            Self::TabFile(path) => write!(f, "can't read from file: {path}!"),
            Self::TimestampParse(time) => write!(
                f,
                "Something's wrong with either the system clock or the job delay. Jobtime of {time} is out of range for parsing into a timestamp."
            ),
            Self::TsDir(err) => write!(f, "Can't create spooldir(s): {err}"),
            Self::TsFileChown(path) => write!(f, "Can't chown timestamp file {path}"),
            Self::TsFileCloseOnExec(path, errno) => {
                write!(f, "Failed to set close-on-exec flag for {path}: {errno}")
            }
            Self::TsFileOpen(ident) => write!(f, "Can't open timestamp file for job `{ident}`"),
            Self::TsFilePermissions(path, err) => write!(f, "Can't chmod timestamp file {path}: {err}"),
            Self::TsFileRead(ident, err) => write!(f, "Error reading timestamp file {ident}: {err}"),
            Self::TsFileUpdate(ident) => write!(f, "Can't write timestamp file for job `{ident}`"),
            Self::Username => write!(f, "Can't determine current username (getpwuid error)"),
            Self::WaitPid(errno) => write!(f, "waitpid() error: {errno}"),
        }?;

        if process::id() == get_primary_pid() {
            write!(f, "\nanacron: Aborted")?;
        }

        Ok(())
    }
}

impl error::Error for CriticalError {}

pub struct AppResult(ProcessResult<()>);

impl Termination for AppResult {
    fn report(self) -> ExitCode {
        match self.0 {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                if LOGGER_INITIALIZED.load(Ordering::Relaxed) {
                    error!("{err}");
                } else {
                    eprintln!("{err}");
                }
                ExitCode::FAILURE
            }
        }
    }
}

impl From<ProcessResult<()>> for AppResult {
    fn from(value: ProcessResult<()>) -> Self {
        Self(value)
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn test_arg_error_display() {
        let err = CriticalError::Arg(Rc::from("--verbose"));
        let msg = err.to_string();
        assert!(msg.contains("--verbose"));
        assert!(msg.contains("invalid option"));
    }

    #[test]
    fn test_arg_parse_error_display() {
        let err = CriticalError::ArgParse;
        assert!(err.to_string().contains("argument parsing"));
    }

    #[test]
    fn test_failed_tests_error_display() {
        let err = CriticalError::FailedTests;
        assert!(err.to_string().contains("Testing failed"));
    }

    #[test]
    fn test_tab_file_error_display() {
        let path = "/etc/anacrontab";
        let err = CriticalError::TabFile(Rc::from(path));
        let msg = err.to_string();
        assert!(msg.contains(path));
        assert!(msg.contains("can't read from file"));
    }
}
