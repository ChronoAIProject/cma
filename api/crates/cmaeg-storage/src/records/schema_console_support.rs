//! Shared error and deadlines for Console session persistence.
use std::time::Duration;

pub const TIMEOUT: Duration = Duration::from_secs(3);
pub const SERVER_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreError {
    Unavailable,
    Invalid,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "console session storage unavailable",
            Self::Invalid => "invalid console session storage input",
        })
    }
}
impl std::error::Error for StoreError {}

pub async fn bounded<T>(
    operation: &'static str,
    future: impl std::future::Future<Output = Result<T, StoreError>>,
) -> Result<T, StoreError> {
    let result = tokio::time::timeout(TIMEOUT, future)
        .await
        .unwrap_or(Err(StoreError::Unavailable));
    if result.is_err() {
        tracing::warn!(target: "cmaeg::console::session_backend::mongo", operation, "console session storage operation failed");
    }
    result
}
