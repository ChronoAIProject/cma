//! Qualification of one direct manual runtime update.
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_direct_attempt_rules_spec.rs");

// Rule — Direct admission retains a valid Sandbox only when the returned ID is the queued ID.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures qualified_direct_sandbox_rule(valid, observed, expected, accepted)))]
pub fn qualified_direct_sandbox(valid: bool, observed: &str, expected: &str) -> bool {
    valid && observed == expected
}

// Rule — Only a Paused Sandbox enters direct lost Revive recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(paused => ensures direct_update_paused_rule(status, paused)))]
pub fn direct_update_paused(status: SandboxStatus) -> bool {
    matches!(status, SandboxStatus::Paused)
}

// Rule — A present binding hold defers direct admission unless manual update is allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(defer => ensures direct_binding_hold_rule(held, allowed, defer)))]
pub fn direct_binding_hold(held: bool, allowed: bool) -> bool {
    held && !allowed
}

// Rule — An already-open or active update waits only when the observed operation is PauseSandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(defer => ensures direct_pause_in_flight_rule(operation, defer)))]
pub fn direct_pause_in_flight(operation: Option<MajorOpKind>) -> bool {
    matches!(operation, Some(MajorOpKind::PauseSandbox))
}

// Rule — The current placement must own the exact queued Sandbox bucket.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures direct_bucket_assigned_rule(assigned, bucket, owned)))]
pub fn direct_bucket_assigned(assigned: &[u16], bucket: u16) -> bool {
    assigned.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == (*candidate == bucket)))]
        |candidate: &u16| *candidate == bucket,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectStoreFailure {
    Conflict,
    Missing,
    Unavailable,
    Other,
}

// Rule — Unavailable reads defer quietly. Other read failures keep their diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_read_failure_rule(failure, result)))]
pub fn direct_read_failure(failure: DirectStoreFailure) -> (&'static str, bool) {
    if matches!(failure, DirectStoreFailure::Unavailable) {
        ("store_unavailable", false)
    } else {
        ("store_error", true)
    }
}

// Rule — A conflicted Revive recovery defers as conflict. Other failures and timeouts defer as unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures direct_recovery_failure_rule(failure, reason)))]
pub fn direct_recovery_failure(failure: Option<DirectStoreFailure>) -> &'static str {
    if matches!(failure, Some(DirectStoreFailure::Conflict)) {
        "lost_revive_conflict"
    } else {
        "lost_revive_unavailable"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DirectScheduleFailure {
    RecheckOwnership,
    Finished,
    DeferUnavailable,
    Refused,
}

// Rule — A schedule conflict rechecks placement, a missing Sandbox completes, and an unavailable store defers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_schedule_failure_rule(failure, result)))]
pub fn direct_schedule_failure(failure: DirectStoreFailure) -> DirectScheduleFailure {
    match failure {
        DirectStoreFailure::Conflict => DirectScheduleFailure::RecheckOwnership,
        DirectStoreFailure::Missing => DirectScheduleFailure::Finished,
        DirectStoreFailure::Unavailable => DirectScheduleFailure::DeferUnavailable,
        DirectStoreFailure::Other => DirectScheduleFailure::Refused,
    }
}
