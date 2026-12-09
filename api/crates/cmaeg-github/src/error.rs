#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationError {
    Invalid,
    Signature,
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Invalid => "invalid GitHub request",
            Self::Signature => "GitHub webhook signature was refused",
        })
    }
}

impl std::error::Error for ValidationError {}
