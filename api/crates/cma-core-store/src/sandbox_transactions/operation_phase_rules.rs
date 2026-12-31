//! Decide the fence, rollback marker and retry steps of one Sandbox operation.

use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
use cma_sandbox_domain::lease::MajorOpKind;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("operation_phase_rules_spec.rs");

/// Rule — A guarded write is confirmed only when it applied. A refused write names its own reason.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures confirmed_transition_rule(outcome, confirmed)))]
pub fn confirmed_transition(outcome: TransitionOutcome) -> Confirmed<()> {
    match outcome {
        TransitionOutcome::Applied => Confirmed::Applied(()),
        TransitionOutcome::StaleFence => Confirmed::StaleFence,
        TransitionOutcome::Superseded => Confirmed::Superseded,
    }
}

/// Rule — Only the current fence continues to the write.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures fence_refusal_rule(fence, refusal)))]
pub fn fence_refusal<T>(fence: FenceCheck) -> Option<Confirmed<T>> {
    match fence {
        FenceCheck::StaleFence => Some(Confirmed::StaleFence),
        FenceCheck::Superseded => Some(Confirmed::Superseded),
        FenceCheck::Current => None,
    }
}

/// Rule — A claim whose exact row was not found is never confirmed, also when its fence is still current.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures missing_claim_rule(fence, refused)))]
pub fn missing_claim(fence: FenceCheck) -> Confirmed<()> {
    match fence {
        FenceCheck::StaleFence => Confirmed::StaleFence,
        FenceCheck::Current | FenceCheck::Superseded => Confirmed::Superseded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerAdmission {
    Admitted(RollbackCause),
    /// No row holds the marker and the caller names no cause.
    Superseded,
    /// The cause does not apply to this operation.
    Conflict,
}

/// Rule — A marker needs a cause, and the cause must apply to the operation.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures marker_admission_rule(cause, applies, admission)))]
pub fn marker_admission(cause: Option<RollbackCause>, applies: bool) -> MarkerAdmission {
    match cause {
        None => MarkerAdmission::Superseded,
        Some(cause) if applies => MarkerAdmission::Admitted(cause),
        Some(_) => MarkerAdmission::Conflict,
    }
}

/// Rule — Only an image update records its failed request with the marker.
#[cfg_attr(verus_keep_ghost, verus_spec(parks => ensures marker_parks_update_rule(kind, parks)))]
pub fn marker_parks_update(kind: MajorOpKind) -> bool {
    matches!(kind, MajorOpKind::UpdateSandboxImage)
}

/// Rule — Only a deadline marker waits for the database clock to reach the deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures marker_awaits_deadline_rule(cause, waits)))]
pub fn marker_awaits_deadline(cause: RollbackCause) -> bool {
    matches!(cause, RollbackCause::Deadline)
}

/// Rule — Usage is saved only with an applied marker that also changed the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(saves => ensures marker_saves_usage_rule(written, parked, saves)))]
pub fn marker_saves_usage(written: &Confirmed<()>, parked: bool) -> bool {
    match written {
        Confirmed::Applied(()) => parked,
        _ => false,
    }
}

/// Rule — A written marker returns its receipt. A refused marker returns none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_receipt_rule(written, receipt, result)))]
pub fn marker_receipt<T>(written: Confirmed<()>, receipt: T) -> Confirmed<T> {
    match written {
        Confirmed::Applied(()) => Confirmed::Applied(receipt),
        Confirmed::Replayed(()) => Confirmed::Replayed(receipt),
        Confirmed::StaleFence => Confirmed::StaleFence,
        Confirmed::Superseded => Confirmed::Superseded,
    }
}

/// The recorded cause and, for an image update, its recorded failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq)]
pub struct RollbackMarker<F> {
    pub cause: RollbackCause,
    pub failure: Option<F>,
}

/// Rule — The answer keeps the recorded cause and how it was confirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(cause => ensures marker_cause_rule(marker, cause)))]
pub fn marker_cause<F>(marker: Confirmed<RollbackMarker<F>>) -> Confirmed<RollbackCause> {
    match marker {
        Confirmed::Applied(marker) => Confirmed::Applied(marker.cause),
        Confirmed::Replayed(marker) => Confirmed::Replayed(marker.cause),
        Confirmed::StaleFence => Confirmed::StaleFence,
        Confirmed::Superseded => Confirmed::Superseded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryAdmission {
    Attempt(u32),
    PastDeadline,
    Exhausted,
}

/// Rule — A retry starts at or before the deadline and takes the next attempt number. The deadline is judged first.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures retry_admission_rule(ready_at_ms, deadline_at_ms, attempt, retry)))]
pub fn retry_admission(ready_at_ms: i64, deadline_at_ms: i64, attempt: u32) -> RetryAdmission {
    if ready_at_ms > deadline_at_ms {
        return RetryAdmission::PastDeadline;
    }
    match attempt.checked_add(1) {
        Some(next) => RetryAdmission::Attempt(next),
        None => RetryAdmission::Exhausted,
    }
}

/// Rule — Refreshed custody serves the same attempt only under its own fence.
#[cfg_attr(verus_keep_ghost, verus_spec(serves => ensures refreshed_fence_rule(current, held, serves)))]
pub fn refreshed_fence(current: u64, held: u64) -> bool {
    current == held
}
