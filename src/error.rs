use std::{ffi::OsString, io, rc::Rc};

use getargs::Opt;
use nix::errno::Errno;

pub type ProcessResult<'a, T> = Result<T, CriticalError<'a>>;

pub enum CriticalError<'a> {
    ForkError,
    TabFileError(&'a str),
    ArgParseError,
    ArgError(Opt<&'a str>),
    NavigateRootError,
    ProgramRunError(Rc<String>),
    TsFileOpenError(Rc<String>),
    TsFileCloseOnExecError(OsString, Errno),
    TsFileChownError(OsString),
    TsFilePermissionsError(OsString, io::Error),
    TsFileUpdateError(Rc<String>),
}

// Impl Debug manually because fn main() -> ProcessResult<...> returns Debug instead of Display for some reason
impl<'a> std::fmt::Debug for CriticalError<'a> {
    fn fmt<'b>(&self, f: &mut std::fmt::Formatter<'b>) -> std::fmt::Result {
        match self {
            CriticalError::ForkError => write!(f, "can't fork process!"),
            CriticalError::TabFileError(path) => write!(f, "can't read from file: {path}!"),
            CriticalError::ArgParseError => write!(f, "argument parsing error"),
            CriticalError::ArgError(opt) => {
                let mut s_char = [0; 4];
                let e_val: &str = match opt {
                    Opt::Short(s) => s.encode_utf8(&mut s_char),
                    Opt::Long(l) => l,
                };
                write!(
                    f,
                    "anacron: invalid option: {e_val}\ntype: `anacron -h' for more information"
                )
            }
            CriticalError::NavigateRootError => write!(f, "Can't navigate to '/'!"),
            CriticalError::ProgramRunError(cmd) => {
                write!(f, "an error occurred when trying to run the command: {cmd}!")
            }
            CriticalError::TsFileOpenError(ident) => write!(f, "Can't open timestamp file for job {ident}"),
            CriticalError::TsFileCloseOnExecError(path, errno) => {
                write!(f, "Failed to set close-on-exec flag for {path:?}: {errno}")
            }
            CriticalError::TsFileChownError(path) => write!(f, "Can't chown timestamp file {path:?}"),
            CriticalError::TsFilePermissionsError(path, e) => write!(f, "Can't chmod timestamp file {path:?}: {e}"),
            CriticalError::TsFileUpdateError(ident) => write!(f, "Can't write timestamp file for job {ident}"),
        }
    }
}

impl<'a> std::fmt::Display for CriticalError<'a> {
    fn fmt<'b>(&self, f: &mut std::fmt::Formatter<'b>) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl<'a> std::error::Error for CriticalError<'a> {}
