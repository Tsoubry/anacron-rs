use std::{ffi::OsString, io, rc::Rc};

use nix::errno::Errno;

pub type ProcessResult<T> = Result<T, CriticalError>;

pub enum CriticalError {
    ForkError,
    TabFileError(String),
    ArgParseError,
    ArgError(String),
    NavigateRootError,
    ProgramRunError,
    TsDirError(io::Error),
    TsFileOpenError(Rc<String>),
    TsFileCloseOnExecError(OsString, Errno),
    TsFileChownError(OsString),
    TsFilePermissionsError(OsString, io::Error),
    TsFileUpdateError(Rc<String>),
    EnvVarGetSetError,
    SetEnvError,
}

// Impl Debug manually because fn main() -> ProcessResult<...> returns Debug instead of Display for some reason
impl std::fmt::Debug for CriticalError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            CriticalError::ForkError => write!(f, "can't fork process!"),
            CriticalError::TabFileError(path) => write!(f, "can't read from file: {path}!"),
            CriticalError::ArgParseError => write!(f, "argument parsing error"),
            CriticalError::ArgError(opt) => {
                write!(
                    f,
                    "anacron: invalid option: {opt}\ntype: `anacron -h' for more information"
                )
            }
            CriticalError::NavigateRootError => write!(f, "Can't navigate to '/'!"),
            CriticalError::ProgramRunError => write!(f, "execl() error"), // TODO: awful message from the original
            // anacron, better: an error occurred when
            // trying to run the command: {cmd}!
            CriticalError::TsDirError(e) => write!(f, "Can't create spooldir(s): {e}"),
            CriticalError::TsFileOpenError(ident) => write!(f, "Can't open timestamp file for job {ident}"),
            CriticalError::TsFileCloseOnExecError(path, errno) => {
                write!(f, "Failed to set close-on-exec flag for {path:?}: {errno}")
            }
            CriticalError::TsFileChownError(path) => write!(f, "Can't chown timestamp file {path:?}"),
            CriticalError::TsFilePermissionsError(path, e) => write!(f, "Can't chmod timestamp file {path:?}: {e}"),
            CriticalError::TsFileUpdateError(ident) => write!(f, "Can't write timestamp file for job {ident}"),
            CriticalError::EnvVarGetSetError => write!(
                f,
                "An error occurred when trying to get or set environment variables. This should never happen!"
            ),
            CriticalError::SetEnvError => write!(f, "Can't set the environment"),
        }
    }
}

impl std::fmt::Display for CriticalError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl std::error::Error for CriticalError {}

impl From<io::Error> for CriticalError {
    fn from(value: io::Error) -> Self {
        CriticalError::TsDirError(value)
    }
}
