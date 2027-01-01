//! Who may work on a pool target, and what the record of that work changes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::warm_pool::{WarmPoolStatus, DEFAULT_COLD_IDLE_TTL_MS};
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
include!("target_operation_spec.rs");

/// The names that a new on-demand target carries.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ColdTargetRequest<'a> {
    pub pool: &'a str,
    /// The original image text supplied for the target.
    pub image: &'a str,
    pub operation: &'a str,
    pub owner: &'a str,
    pub idle_ttl_ms: Option<i64>,
}

/// What a recorded observation changes besides the observed values.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObservationWrite {
    pub ends_lease: bool,
    pub advances_revision: bool,
}

/// The operator request that a recorded observation finishes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishedRequest {
    /// The request that the observation names.
    Named,
    /// The request that the target stored with the ended operation.
    Stored,
    None,
}

/// Rule — An on-demand target needs a pool, an image, an operation and an owner, and no negative idle time.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cold_target_request_rule(request, r)))]
pub fn cold_target_request_complete(request: &ColdTargetRequest<'_>) -> bool {
    !request.pool.is_empty()
        && nonblank(request.image)
        && !request.operation.is_empty()
        && !request.owner.is_empty()
        && !matches!(request.idle_ttl_ms, Some(ttl) if ttl < 0)
}

/// Rule — A new on-demand target stores its configured TTL or the default when omitted.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cold_target_initial_idle_ttl_rule(configured, r)))]
pub const fn cold_target_initial_idle_ttl(configured: Option<i64>) -> i64 {
    match configured {
        Some(ttl) => ttl,
        None => DEFAULT_COLD_IDLE_TTL_MS,
    }
}

/// Rule — A stored on-demand target is used again only while it is preparing or active.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cold_target_reuse_rule(status, r)))]
pub fn cold_target_reusable(status: WarmPoolStatus) -> bool {
    match status {
        WarmPoolStatus::Preparing | WarmPoolStatus::Active => true,
        WarmPoolStatus::Draining | WarmPoolStatus::Removing | WarmPoolStatus::Retired => false,
    }
}

/// Rule — A member that asks for a lease names the pool, the operation and itself.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures operation_names_rule(pool, operation, owner, r)))]
pub fn operation_names_complete(pool: &str, operation: &str, owner: &str) -> bool {
    !pool.is_empty() && !operation.is_empty() && !owner.is_empty()
}

/// Rule — Only a successful observation ends the lease, if it asks for that. The revision of a draining target stays.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures observation_write_rule(failed, last, status, r)))]
pub fn observation_write(failed: bool, last: bool, status: WarmPoolStatus) -> ObservationWrite {
    let ends_lease = !failed && last;
    ObservationWrite {
        ends_lease,
        advances_revision: ends_lease && !matches!(status, WarmPoolStatus::Draining),
    }
}

/// Rule — A written observation finishes the request it names. If it names none and ends the operation, it finishes the stored request of that operation only.
#[cfg_attr(verus_keep_ghost, verus_spec(r =>
    ensures finished_request_rule(written, named, ends_lease, operation, stored, r),
))]
pub fn finished_request(
    written: bool,
    named: bool,
    ends_lease: bool,
    operation: Option<&str>,
    stored: Option<&str>,
) -> FinishedRequest {
    if !written {
        return FinishedRequest::None;
    }
    if named {
        return FinishedRequest::Named;
    }
    match (operation, stored) {
        (Some(operation), Some(stored)) if ends_lease && operation == stored => {
            FinishedRequest::Stored
        }
        _ => FinishedRequest::None,
    }
}
