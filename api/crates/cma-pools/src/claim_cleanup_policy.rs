//! Admission of a pool identity read from a cleanup claim lease.

use cma_types::OutboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("claim_cleanup_policy_spec.rs");

/// A stored ID must contain a visible character and exclude Unicode controls.
/// Rule — Refuse an empty, whitespace-only or control-bearing stored pool ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_pool_id_rule(value, result)))]
pub fn cleanup_pool_id_valid(value: &str) -> bool {
    let nonblank = value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !scalar.is_whitespace()))]
        |scalar: char| !scalar.is_whitespace(),
    );
    nonblank
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == cleanup_control_character(scalar)))]
            |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupLeasePoolError {
    Malformed,
    DifferentPool,
}

/// The settled debt can release capacity only for its own pool.
/// Rule — Require the settled pool for detach and preserve the cleanup pool ID validity check.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures claim_detach_pool_rule(kind, expected, stored, result),
))]
pub fn authorize_claim_detach_pool(
    kind: PoolClaimDetachKind,
    expected: &str,
    stored: &str,
) -> Result<(), CleanupLeasePoolError> {
    if matches!(kind, PoolClaimDetachKind::Cleanup) && !cleanup_pool_id_valid(stored) {
        return Err(CleanupLeasePoolError::Malformed);
    }
    if expected != stored {
        return Err(CleanupLeasePoolError::DifferentPool);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PoolClaimDetachKind {
    Adoption,
    Cleanup,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PoolClaimDetachWrite<'a> {
    pub pool_id: &'a str,
    pub min_active_claims: i64,
    pub active_claims_delta: i64,
    pub detached_at_ms: i64,
    pub updated_at_ms: Option<i64>,
}

/// Rule — Preserve the distinct adoption and cleanup claim-counter write frames.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_claim_detach_write_rule(kind, pool_id, now_ms, result),
))]
pub fn pool_claim_detach_write(
    kind: PoolClaimDetachKind,
    pool_id: &str,
    now_ms: i64,
) -> Option<PoolClaimDetachWrite<'_>> {
    let updated_at_ms = match kind {
        PoolClaimDetachKind::Adoption => Some(now_ms),
        PoolClaimDetachKind::Cleanup => {
            if !cleanup_pool_id_valid(pool_id) {
                return None;
            }
            None
        }
    };
    Some(PoolClaimDetachWrite {
        pool_id,
        min_active_claims: 1,
        active_claims_delta: -1,
        detached_at_ms: now_ms,
        updated_at_ms,
    })
}

/// Rule — Require exactly one row to match the guarded pool write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_write_matched_rule(matched, result)))]
pub fn pool_write_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PoolClaimFinish {
    NotAttempted,
    Applied(OutboxStatus),
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolClaimCleanupStep {
    Defer,
    Finish,
    Stop,
    DeleteLease,
}

/// Rule — Confirm finality before finishing the debt and require applied settlement before removing the lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_claim_cleanup_step_rule(finality, finish, result),
))]
pub fn pool_claim_cleanup_step(finality: bool, finish: PoolClaimFinish) -> PoolClaimCleanupStep {
    if !finality {
        return PoolClaimCleanupStep::Defer;
    }
    match finish {
        PoolClaimFinish::NotAttempted => PoolClaimCleanupStep::Finish,
        PoolClaimFinish::Applied(OutboxStatus::Settled) => PoolClaimCleanupStep::DeleteLease,
        PoolClaimFinish::Applied(
            OutboxStatus::GuardPending | OutboxStatus::Pending | OutboxStatus::DeadLetter,
        )
        | PoolClaimFinish::Superseded => PoolClaimCleanupStep::Stop,
    }
}
