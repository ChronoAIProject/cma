//! Discovery reads that prove the API before a service instance registers.
use std::future::Future;
#[cfg(test)]
use std::time::Duration;

use super::{api_error, unavailable};
use crate::Result;

#[cfg(test)]
const ATTEMPT_LIMIT: Duration = Duration::from_secs(2);
#[cfg(test)]
const ATTEMPTS: u32 = 5;

/// Repeat only a read that gave no answer. An API error is an answer.
pub(super) async fn read<T, F>(resource: &'static str, request: impl Fn() -> F) -> Result<T>
where
    F: Future<Output = kube::Result<T>>,
{
    match cma_sandbox_adapter::connection::read_discovery(resource, request).await {
        Some(answer) => answer.map_err(api_error),
        None => Err(unavailable("Kubernetes API discovery gave no answer")),
    }
}

#[cfg(test)]
mod tests;
