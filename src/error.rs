
pub type ProcessResult<T> = Result<T, CriticalError>;

#[derive(Debug)]
pub enum CriticalError {
    MyBad,
}

impl std::error::Error for CriticalError {}

impl std::fmt::Display for CriticalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CriticalError::MyBad => write!(f, "My bad"),
        }
    }
}
