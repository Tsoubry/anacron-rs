pub type ProcessResult<T> = Result<T, CriticalError>;

#[derive(Debug)]
pub enum CriticalError {
    ForkError,
}

impl std::error::Error for CriticalError {}

impl std::fmt::Display for CriticalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CriticalError::ForkError => write!(f, "Can't fork process!"),
        }
    }
}
