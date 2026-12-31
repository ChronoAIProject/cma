//! Bound buffered interaction requests by the bytes reserved for each body.
use axum::{
    body::{to_bytes, Body, Bytes, HttpBody as _},
    http::StatusCode,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("body_intake_spec.rs");

// Rule — The already owned reservation can be reused through the last allowed byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reusable_charge_rule(held, maximum, result)))]
pub fn reusable_charge(held: usize, maximum: usize) -> bool {
    held <= maximum
}

// Rule — Reserve the full route for an uncertain stream and cap any exact length before acquiring Tokio permits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures body_reservation_rule(hint, maximum, result)))]
pub fn body_reservation(hint: Option<u64>, maximum: usize) -> u32 {
    let limit = maximum as u64;
    let charge = match hint {
        Some(length) if length < limit => length,
        _ => limit,
    };
    charge as u32
}

// Rule — A successful read keeps its exact byte count and can never grow the held reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_charge_rule(reserved, observed, result)))]
pub fn retained_charge(reserved: usize, observed: usize) -> Option<usize> {
    if observed > reserved {
        None
    } else {
        Some(observed)
    }
}

#[derive(Clone)]
pub struct VerifiedBodyBudget(Arc<OwnedSemaphorePermit>);

impl VerifiedBodyBudget {
    // formal: no decision — Retain the supplied shared reservation in the request extension.
    pub fn new(permit: Arc<OwnedSemaphorePermit>) -> Self {
        Self(permit)
    }
}

// formal: core — Recover the charged permit only from the sole surviving request extension. | body_intake::reusable_charge
pub fn take(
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
    {
        if reusable_charge(permit.num_permits(), maximum) {
            return Ok(permit);
        }
    }
    reserve(pool, request.body(), maximum)
}

// formal: core — Use the transport size hint and the route ceiling to acquire permits without waiting. | body_intake::body_reservation
pub fn reserve(
    pool: &Arc<Semaphore>,
    body: &Body,
    maximum: usize,
) -> Result<OwnedSemaphorePermit, TryAcquireError> {
    // Unknown-length input still needs the entire route allowance up front.
    let limit = body_reservation(body.size_hint().exact(), maximum);
    pool.clone().try_acquire_many_owned(limit)
}

// formal: core — Observe the timer and bounded read and retain only the bytes the collector delivered. | body_intake::retained_charge
pub async fn collect(
    body: Body,
    mut permit: OwnedSemaphorePermit,
) -> Result<(Bytes, OwnedSemaphorePermit), StatusCode> {
    let bytes = tokio::time::timeout(Duration::from_secs(5), to_bytes(body, permit.num_permits()))
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
    // A size hint is never trusted beyond the bound enforced by to_bytes.
    let charge = retained_charge(permit.num_permits(), bytes.len())
        .ok_or(StatusCode::PAYLOAD_TOO_LARGE)?;
    let buffered = permit.split(charge).expect("bounded by the permit");
    Ok((bytes, buffered))
}

#[cfg(test)]
#[path = "body_intake_tests.rs"]
mod tests;
