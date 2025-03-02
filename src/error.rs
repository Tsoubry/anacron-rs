pub type ProcessResult<T> = Result<T, CriticalError>;

#[derive(Debug)]
pub enum CriticalError {
    ForkError,
    TabFileError(String),
    ArgError(String),
}

impl std::error::Error for CriticalError {}

impl std::fmt::Display for CriticalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CriticalError::ForkError => write!(f, "Can't fork process!"),
            CriticalError::TabFileError(path) => write!(f, "Can't read from file: {path}!"),
            CriticalError::ArgError(opt) => write!(
                f,
                "anacron: invalid option: {opt}\ntype: `anacron -h' for more information"
            ),
        }
    }
}
