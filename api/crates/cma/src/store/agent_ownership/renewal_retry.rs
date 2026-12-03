//! Retry a complete ownership renewal attempt after a confirmed abort.

use super::OwnershipError;
use std::time::Duration;
use tokio::time::Instant;

pub(super) enum AttemptError {
    Domain(OwnershipError),
    Driver(mongodb::error::Error),
}

pub(super) enum AttemptOutcome<T> {
    Finished(T),
    Retry(mongodb::error::Error),
}

impl From<mongodb::error::Error> for AttemptError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

#[async_trait::async_trait]
pub(super) trait RenewalAttempt: Send {
    type Output: Send;

    async fn attempt(&mut self) -> Result<AttemptOutcome<Self::Output>, OwnershipError>;
    fn observe_retry(&mut self, error: &mongodb::error::Error);
    fn observe_backoff(&mut self, _elapsed: Duration) {}
}

pub(super) async fn retry_renewal<A: RenewalAttempt>(
    mut attempt: A,
) -> Result<A::Output, OwnershipError> {
    let mut delay = Duration::from_millis(5);
    loop {
        let aborted = match attempt.attempt().await? {
            AttemptOutcome::Finished(result) => return Ok(result),
            AttemptOutcome::Retry(error) => error,
        };
        attempt.observe_retry(&aborted);
        let backoff = Instant::now();
        tokio::time::sleep(delay).await;
        attempt.observe_backoff(backoff.elapsed());
        delay = (delay * 2).min(Duration::from_millis(50));
    }
}

pub(super) fn is_write_conflict(error: &mongodb::error::Error) -> bool {
    use mongodb::error::{ErrorKind, WriteFailure};
    match error.kind.as_ref() {
        ErrorKind::Command(error) => error.code == 112,
        ErrorKind::Write(WriteFailure::WriteError(error)) => error.code == 112,
        _ => false,
    }
}
