//! Bound buffered interaction requests by the bytes reserved for each body.
use axum::{
    body::{to_bytes, Body, Bytes, HttpBody as _},
    http::StatusCode,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

#[derive(Clone)]
pub(super) struct VerifiedBodyBudget(pub(super) Arc<OwnedSemaphorePermit>);

pub(super) fn take(
    pool: &Arc<Semaphore>,
    request: &mut axum::extract::Request,
    maximum: usize,
) -> Result<OwnedSemaphorePermit, TryAcquireError> {
    // A signed peer was already charged by the ingress audit. A cloned request
    // must acquire its own reservation before buffering another copy.
    if let Some(permit) = request
        .extensions_mut()
        .remove::<VerifiedBodyBudget>()
        .and_then(|budget| Arc::try_unwrap(budget.0).ok())
        .filter(|permit| permit.num_permits() <= maximum)
    {
        return Ok(permit);
    }
    reserve(pool, request.body(), maximum)
}

pub(super) fn reserve(
    pool: &Arc<Semaphore>,
    body: &Body,
    maximum: usize,
) -> Result<OwnedSemaphorePermit, TryAcquireError> {
    // Unknown-length input still needs the entire route allowance up front.
    let limit = body
        .size_hint()
        .exact()
        .unwrap_or(u64::MAX)
        .min(maximum as u64);
    pool.clone().try_acquire_many_owned(limit as u32)
}

pub(super) async fn collect(
    body: Body,
    mut permit: OwnedSemaphorePermit,
) -> Result<(Bytes, OwnedSemaphorePermit), StatusCode> {
    let bytes = tokio::time::timeout(Duration::from_secs(5), to_bytes(body, permit.num_permits()))
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
    // A size hint is never trusted beyond the bound enforced by to_bytes.
    let buffered = permit.split(bytes.len()).expect("bounded by the permit");
    Ok((bytes, buffered))
}

#[cfg(test)]
#[path = "body_intake_tests.rs"]
mod tests;
