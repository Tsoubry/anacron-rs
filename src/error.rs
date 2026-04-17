use std::{ffi::OsString, io, rc::Rc};

use nix::errno::Errno;

pub type ProcessResult<T> = Result<T, CriticalError>;

pub enum CriticalError {
    Fork,
    TabFile(String),
    ArgParse,
    Arg(String),
    NavigateRoot,
    ProgramRun(String, Errno),
    Command(String),
    TsDir(io::Error),
    TsFileOpen(Rc<String>),
    TsFileCloseOnExec(OsString, Errno),
    TsFileChown(OsString),
    TsFilePermissions(OsString, io::Error),
    TsFileUpdate(Rc<String>),
    EnvVarGetSet,
    SetEnv,
    TimestampParse(i64),
}

// Impl Debug manually because fn main() -> ProcessResult<...> returns Debug instead of Display for some reason
impl std::fmt::Debug for CriticalError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            CriticalError::Fork => write!(f, "can't fork process!"),
            CriticalError::TabFile(path) => write!(f, "can't read from file: {path}!"),
            CriticalError::ArgParse => write!(f, "argument parsing error"),
            CriticalError::Arg(opt) => {
                write!(
                    f,
                    "anacron: invalid option: {opt}\ntype: `anacron -h' for more information"
                )
            }
            CriticalError::NavigateRoot => write!(f, "Can't navigate to '/'!"),
            CriticalError::ProgramRun(cmd, errno) => {
                write!(f, "execl() error: '{errno}' when trying to run command: {cmd}")
            }
            CriticalError::Command(cmd) => write!(f, "invalid command: {cmd}"),
            CriticalError::TsDir(e) => write!(f, "Can't create spooldir(s): {e}"),
            CriticalError::TsFileOpen(ident) => write!(f, "Can't open timestamp file for job {ident}"),
            CriticalError::TsFileCloseOnExec(path, errno) => {
                write!(f, "Failed to set close-on-exec flag for {path:?}: {errno}")
            }
            CriticalError::TsFileChown(path) => write!(f, "Can't chown timestamp file {path:?}"),
            CriticalError::TsFilePermissions(path, e) => write!(f, "Can't chmod timestamp file {path:?}: {e}"),
            CriticalError::TsFileUpdate(ident) => write!(f, "Can't write timestamp file for job {ident}"),
            CriticalError::EnvVarGetSet => write!(
                f,
                "An error occurred when trying to get or set environment variables. This should never happen!"
            ),
            CriticalError::SetEnv => write!(f, "Can't set the environment"),
            CriticalError::TimestampParse(time) => write!(
                f,
                "Something's wrong with either the system clock or the job delay. Jobtime of {time} is out of range for parsing into a timestamp."
            ),
        }
    }
}

impl std::fmt::Display for CriticalError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for CriticalError {}

impl From<io::Error> for CriticalError {
    fn from(value: io::Error) -> Self {
        CriticalError::TsDir(value)
    }
}
