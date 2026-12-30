//! Discovery reads that prove the API before a service instance registers.
use std::{future::Future, time::Duration};

use super::{api_error, unavailable};
use crate::Result;

/// The complete check normally takes well under a second. The first request of
/// a new Pod can stay without an answer, while a later one on a new connection
/// succeeds, so replace a silent attempt early.
const ATTEMPT_LIMIT: Duration = Duration::from_secs(2);
const ATTEMPTS: u32 = 5;

/// Repeat only a read that gave no answer. An API error is an answer.
pub(super) async fn read<T, F>(resource: &'static str, request: impl Fn() -> F) -> Result<T>
where
    F: Future<Output = kube::Result<T>>,
{
    for attempt in 1..=ATTEMPTS {
        // Dropping the attempt also closes its unanswered connection.
        match tokio::time::timeout(ATTEMPT_LIMIT, request()).await {
            Ok(answer) => return answer.map_err(api_error),
            Err(_) => tracing::warn!(
                resource,
                attempt,
                "Kubernetes API discovery gave no answer in time"
            ),
        }
    }
    Err(unavailable("Kubernetes API discovery gave no answer"))
}

#[cfg(test)]
mod tests;
