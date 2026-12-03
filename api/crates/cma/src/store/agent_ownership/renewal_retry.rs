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

pub(super) async fn retry_renewal<C, T>(
    context: &mut C,
    mut attempt: impl AsyncFnMut(&mut C) -> Result<AttemptOutcome<T>, OwnershipError>,
    mut observe_retry: impl FnMut(&mut C, &mongodb::error::Error),
    mut observe_backoff: impl FnMut(&mut C, Duration),
) -> Result<T, OwnershipError> {
    let mut delay = Duration::from_millis(5);
    loop {
        let aborted = match attempt(context).await? {
            AttemptOutcome::Finished(result) => return Ok(result),
            AttemptOutcome::Retry(error) => error,
        };
        observe_retry(context, &aborted);
        let backoff = Instant::now();
        tokio::time::sleep(delay).await;
        observe_backoff(context, backoff.elapsed());
        delay = (delay * 2).min(Duration::from_millis(50));
    }
}
