use getargs::Opt;

pub type ProcessResult<'a, T> = Result<T, CriticalError<'a>>;

pub enum CriticalError<'a> {
    ForkError,
    TabFileError(&'a str),
    ArgParseError,
    ArgError(Opt<&'a str>),
    NavigateRootError,
    ProgramRunError(String),
    ThreadError,
}

// Impl Debug manually because fn main() -> ProcessResult<...> returns Debug instead of Display for some reason
impl std::fmt::Debug for CriticalError<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CriticalError::ForkError => write!(f, "Can't fork process!"),
            CriticalError::TabFileError(path) => write!(f, "Can't read from file: {path}!"),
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
                write!(f, "An error occurred when trying to run the command: {cmd}!")
            }
            CriticalError::ThreadError => write!(f, "Can't spawn another thread!"),
        }
    }
}

impl std::fmt::Display for CriticalError<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl std::error::Error for CriticalError<'_> {}
