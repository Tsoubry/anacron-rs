use std::{
    error,
    ffi::OsString,
    fmt, io, process,
    process::{ExitCode, Termination},
    rc::Rc,
};

use nix::errno::Errno;

use crate::scheduling::get_primary_pid;

pub type ProcessResult<T> = Result<T, CriticalError>;

#[derive(Debug)]
pub enum CriticalError {
    Arg(String),
    ArgParse,
    Command(String),
    CwdSave,
    EnvVarGetSet,
    ExeclRun,
    FailedTests,
    Fork,
    NavigateRoot,
    SetEnv,
    SetSigHandler,
    SigAction,
    SigProcMask,
    SigSet,
    TabFile(String),
    TimestampParse(i64),
    TsDir(io::Error),
    TsFileChown(OsString),
    TsFileCloseOnExec(OsString, Errno),
    TsFileOpen(Rc<str>),
    TsFilePermissions(OsString, io::Error),
    TsFileUpdate(Rc<str>),
}

#[allow(
    clippy::use_debug,
    clippy::unnecessary_debug_formatting,
    reason = "Some debug fmt is necessary to be able to print items"
)]
impl fmt::Display for CriticalError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            CriticalError::Arg(opt) => {
                write!(
                    f,
                    "anacron: invalid option: {opt}\ntype: `anacron -h' for more information"
                )
            }
            CriticalError::ArgParse => write!(f, "argument parsing error"),
            CriticalError::Command(cmd) => write!(f, "invalid command: {cmd}"),
            CriticalError::CwdSave => write!(f, "Can't save current directory"),
            CriticalError::EnvVarGetSet => write!(
                f,
                "An error occurred when trying to get or set environment variables. This should never happen!"
            ),
            CriticalError::ExeclRun => write!(f, "execl() error"),
            CriticalError::FailedTests => write!(f, "Testing failed!"), // warning logs are already emitted
            CriticalError::Fork => write!(f, "can't fork process!"),
            CriticalError::NavigateRoot => write!(f, "Can't navigate to '/'!"),
            CriticalError::SetEnv => write!(f, "Can't set the environment"),
            CriticalError::SetSigHandler => write!(f, "Failed to set signal handler"), // TODO
            CriticalError::SigAction => write!(f, "sigaction error"),
            CriticalError::SigProcMask => write!(f, "sigprocmask error"),
            CriticalError::SigSet => write!(f, "sigset error"),
            CriticalError::TabFile(path) => write!(f, "can't read from file: {path}!"),
            CriticalError::TimestampParse(time) => write!(
                f,
                "Something's wrong with either the system clock or the job delay. Jobtime of {time} is out of range for parsing into a timestamp."
            ),
            CriticalError::TsDir(err) => write!(f, "Can't create spooldir(s): {err}"),
            CriticalError::TsFileChown(path) => write!(f, "Can't chown timestamp file {path:?}"),
            CriticalError::TsFileCloseOnExec(path, errno) => {
                write!(f, "Failed to set close-on-exec flag for {path:?}: {errno}")
            }
            CriticalError::TsFileOpen(ident) => write!(f, "Can't open timestamp file for job {ident}"),
            CriticalError::TsFilePermissions(path, err) => write!(f, "Can't chmod timestamp file {path:?}: {err}"),
            CriticalError::TsFileUpdate(ident) => write!(f, "Can't write timestamp file for job {ident}"),
        }?;

        if process::id() == get_primary_pid() {
            write!(f, "\nanacron: Aborted")?;
        }

        Ok(())
    }
}

impl error::Error for CriticalError {}

impl From<io::Error> for CriticalError {
    fn from(value: io::Error) -> Self {
        CriticalError::TsDir(value)
    }
}

pub struct AppResult<T>(ProcessResult<T>);

impl<T> Termination for AppResult<T> {
    fn report(self) -> ExitCode {
        match self.0 {
            Ok(_) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        }
    }
}

impl<T> From<ProcessResult<T>> for AppResult<T> {
    fn from(value: ProcessResult<T>) -> Self {
        Self(value)
    }
}
