//! Decide the fence, rollback marker and retry steps of one Sandbox operation.

use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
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
pub fn missing_claim<T>(fence: FenceCheck) -> Confirmed<T> {
    match fence {
        FenceCheck::StaleFence => Confirmed::StaleFence,
        FenceCheck::Current | FenceCheck::Superseded => Confirmed::Superseded,
    }
}

/// The cause of one rollback marker and the operation phase that it is written in.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkerPlan {
    pub cause: RollbackCause,
    pub phase: OpExecPhase,
    /// The write also waits until the database clock reaches the deadline.
    pub awaits_deadline: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerAdmission {
    Admitted(MarkerPlan),
    /// No row holds the marker and the caller names no cause.
    Superseded,
    /// The cause does not apply to this operation.
    Conflict,
}

/// Rule — The recorded cause wins over the named one and stays in its rollback phase. A new cause moves the executing operation, and only a new deadline waits for the clock. Either cause must apply to the operation.
#[cfg_attr(verus_keep_ghost, verus_spec(admission =>
    requires
        marker_answers(recorded, named, applies),
    ensures marker_admission_rule(recorded, named, applies, admission)
))]
pub fn marker_admission(
    recorded: Option<RollbackCause>,
    named: Option<RollbackCause>,
    applies: impl FnOnce(RollbackCause) -> bool,
) -> MarkerAdmission {
    let plan = match (recorded, named) {
        (Some(cause), _) => MarkerPlan {
            cause,
            phase: OpExecPhase::FencingRollback,
            awaits_deadline: false,
        },
        (None, Some(cause)) => MarkerPlan {
            cause,
            phase: OpExecPhase::Executing,
            awaits_deadline: marker_awaits_deadline(cause),
        },
        (None, None) => return MarkerAdmission::Superseded,
    };
    if applies(plan.cause) {
        MarkerAdmission::Admitted(plan)
    } else {
        MarkerAdmission::Conflict
    }
}

/// Rule — Only an image update records its failed request with the marker.
#[cfg_attr(verus_keep_ghost, verus_spec(parks => ensures marker_parks_update_rule(kind, parks)))]
pub fn marker_parks_update(kind: MajorOpKind) -> bool {
    matches!(kind, MajorOpKind::UpdateSandboxImage)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParkingRow<R> {
    /// The operation parks nothing.
    Unneeded,
    Recorded(R),
    /// Read the executing row under the predicate of the new marker.
    Ready,
}

/// Rule — An image update parks the row that holds its marker, else the executing row. Another operation reads no further row.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures parking_row_rule(kind, recorded, row)))]
pub fn parking_row<R>(kind: MajorOpKind, recorded: Option<R>) -> ParkingRow<R> {
    if !marker_parks_update(kind) {
        return ParkingRow::Unneeded;
    }
    match recorded {
        Some(row) => ParkingRow::Recorded(row),
        None => ParkingRow::Ready,
    }
}

/// What the parking of the failed request found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parking<S> {
    Unneeded,
    /// The executing row no longer matches the new marker.
    Missing,
    /// The row was read. Nothing is returned when it needs no other write.
    Read(Option<S>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerWrite<S> {
    Superseded,
    Replay,
    Write(Option<S>),
}

/// Rule — A new marker is always written, unless its row is gone. A recorded one is replayed, unless its request must still be parked.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures marker_write_rule(recorded, parking, write)))]
pub fn marker_write<S>(recorded: bool, parking: Parking<S>) -> MarkerWrite<S> {
    match parking {
        Parking::Missing => MarkerWrite::Superseded,
        Parking::Read(Some(parked)) => MarkerWrite::Write(Some(parked)),
        Parking::Unneeded | Parking::Read(None) => {
            if recorded {
                MarkerWrite::Replay
            } else {
                MarkerWrite::Write(None)
            }
        }
    }
}

/// How the request of an image update is parked with its rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateParking<F> {
    NotAdmitted,
    /// The admitted request names another target than the operation.
    Disagrees,
    /// The Sandbox holds no operation or no request.
    Conflict,
    AlreadyParked,
    /// Park the request and keep the failure that it already records.
    Park(Option<F>),
}

/// Rule — Only the admitted target of this operation is parked, and only until its rollback records a failure. The target is judged before the operation and its request.
#[cfg_attr(verus_keep_ghost, verus_spec(parking =>
    requires update_parking_answers(
        admitted, retained, same,
    ),
    ensures update_parking_rule(admitted, retained, same, phase, failure, parking)
))]
pub fn update_parking<T, U, F, E>(
    admitted: Option<T>,
    retained: impl FnOnce() -> Result<U, E>,
    same: impl FnOnce(T, U) -> bool,
    phase: Option<OpExecPhase>,
    failure: Option<Option<F>>,
) -> Result<UpdateParking<F>, E> {
    let Some(admitted) = admitted else {
        return Ok(UpdateParking::NotAdmitted);
    };
    let target = match retained() {
        Ok(target) => target,
        Err(error) => return Err(error),
    };
    if !same(admitted, target) {
        return Ok(UpdateParking::Disagrees);
    }
    Ok(match (phase, failure) {
        (Some(OpExecPhase::FencingRollback), Some(Some(_))) => UpdateParking::AlreadyParked,
        (Some(_), Some(prior)) => UpdateParking::Park(prior),
        _ => UpdateParking::Conflict,
    })
}

/// A parked Sandbox at its first revision follows no stored row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstRevision;

/// Rule — The parked Sandbox replaces exactly the revision before its own.
#[cfg_attr(verus_keep_ghost, verus_spec(replaced => ensures parked_predecessor_rule(parked, replaced)))]
pub fn parked_predecessor<S>(parked: Option<(S, u64)>) -> Result<Option<(S, u64)>, FirstRevision> {
    match parked {
        None => Ok(None),
        Some((_, 0)) => Err(FirstRevision),
        Some((parked, revision)) => Ok(Some((parked, revision - 1))),
    }
}

/// Rule — The marker carries the failure of the Sandbox that was parked with it, and none without one.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures parked_failure_rule(parked, failure)))]
pub fn parked_failure<F>(parked: Option<Option<F>>) -> Option<F> {
    match parked {
        Some(failure) => failure,
        None => None,
    }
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
pub enum MarkerReadback<F> {
    Phase,
    Exact { cause: RollbackCause, failure: F },
}

/// Rule — A marker with a failure is confirmed only by its own cause and failure. Without one the rollback phase confirms it.
#[cfg_attr(verus_keep_ghost, verus_spec(readback => ensures marker_readback_rule(marker, readback)))]
pub fn marker_readback_scope<F>(marker: RollbackMarker<F>) -> MarkerReadback<F> {
    match marker.failure {
        Some(failure) => MarkerReadback::Exact {
            cause: marker.cause,
            failure,
        },
        None => MarkerReadback::Phase,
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingCause;

/// Rule — A rollback without a recorded cause is damaged. No cause is assumed for it.
#[cfg_attr(verus_keep_ghost, verus_spec(cause => ensures stored_cause_rule(stored, cause)))]
pub fn stored_cause<C>(stored: Option<C>) -> Result<C, MissingCause> {
    match stored {
        Some(cause) => Ok(cause),
        None => Err(MissingCause),
    }
}
