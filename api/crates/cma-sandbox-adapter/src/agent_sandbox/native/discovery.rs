//! Discovery reads that prove the API before a service instance registers.
use std::future::Future;
#[cfg(test)]
use std::time::Duration;

use super::{api_error, unavailable};
use cma_sandbox_contract::error::Result;

#[cfg(test)]
const ATTEMPT_LIMIT: Duration = Duration::from_secs(2);
#[cfg(test)]
const ATTEMPTS: u32 = 5;

/// Repeat only a read that gave no answer. An API error is an answer.
// formal: blocked — Translate the original discovery response after the bounded read. | Kubernetes error and retry boundary | Return the first provider error and preserve the exact no-answer refusal. | discovery::tests::an_api_error_is_an_answer_and_is_never_repeated
pub(super) async fn read<T, F>(resource: &'static str, request: impl Fn() -> F) -> Result<T>
where
    F: Future<Output = kube::Result<T>>,
{
    match crate::connection::read_discovery(resource, request).await {
        Some(answer) => answer.map_err(api_error),
        None => Err(unavailable("Kubernetes API discovery gave no answer")),
    }
}

#[cfg(test)]
mod tests;
