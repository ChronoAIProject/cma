//! Image update permit, rollback source and anchor decisions.

use super::PhaseBError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_update_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartTarget<P> {
    Replay(P),
    ReadOriginalStop,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OriginalStop {
    ReserveTarget,
    SuspendThenReserve,
}

// Rule — Boot with the exact stored StartTarget permit or check original stop when no permit exists.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures start_target_result(read, plan)))]
pub fn start_target<P, E>(read: Result<Option<P>, E>) -> Result<StartTarget<P>, E> {
    match read {
        Ok(Some(permit)) => Ok(StartTarget::Replay(permit)),
        Ok(None) => Ok(StartTarget::ReadOriginalStop),
        Err(error) => Err(error),
    }
}

// Rule — Reserve directly only with observed stopped-provider evidence. Otherwise suspend the original first.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures original_stop_result(observed, plan)))]
pub fn original_stop<S, E>(observed: Result<Option<S>, E>) -> Result<OriginalStop, E> {
    match observed {
        Ok(Some(_)) => Ok(OriginalStop::ReserveTarget),
        Ok(None) => Ok(OriginalStop::SuspendThenReserve),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TargetStop<P> {
    OriginalAlreadyStopped { closed_launch: Option<P> },
    StopTarget { closed_launch: P },
    StopOriginal,
}

// Rule — Only a successfully closed launch allows acting on the target if the original cannot be confirmed stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures target_stop_result(closed_launch, original_observation, plan)))]
pub fn target_stop<P, E>(
    closed_launch: Option<P>,
    original_observation: Result<(), E>,
) -> TargetStop<P> {
    match original_observation {
        Ok(()) => TargetStop::OriginalAlreadyStopped { closed_launch },
        Err(_) => match closed_launch {
            Some(closed_launch) => TargetStop::StopTarget { closed_launch },
            None => TargetStop::StopOriginal,
        },
    }
}

// Rule — The anchor can reopen only with a positive, representable signed interval.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining => ensures anchor_budget_result(deadline, now, remaining)))]
pub fn anchor_budget_ms(deadline: i64, now: i64) -> Option<u64> {
    let remaining = i128::from(deadline) - i128::from(now);
    if remaining > 0 && remaining <= i128::from(i64::MAX) {
        Some(remaining as u64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AnchorNext<R> {
    PublishReopen(R),
    Yield,
    RetainedRuntimeUnverified,
    ReadServerTime,
}

// Rule — Recheck the anchor clock only after a retryable failure or a timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures anchor_attempt_result(attempt, next)))]
pub fn anchor_after_attempt<R, Delay, Wake>(
    attempt: Option<Result<R, PhaseBError<Delay, Wake>>>,
) -> AnchorNext<R> {
    match attempt {
        Some(Ok(receipt)) => AnchorNext::PublishReopen(receipt),
        Some(Err(PhaseBError::CustodyLost)) => AnchorNext::Yield,
        Some(Err(PhaseBError::RetainedRuntimeUnverified)) => AnchorNext::RetainedRuntimeUnverified,
        Some(Err(
            PhaseBError::RetryAfter(_)
            | PhaseBError::RetryNativeHomeAt { .. }
            | PhaseBError::Fatal
            | PhaseBError::CreateCredentialExpiry,
        ))
        | None => AnchorNext::ReadServerTime,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AnchorPark<E> {
    KeepOriginal,
    ParkSource,
    SuspendAnchor,
    Refuse(E),
}

// Rule — A stopped original keeps its binding. A stale owner cannot dispatch anchor suspension.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures anchor_park_result(source_stop, original_generation, source_generation, closed_launch, plan)))]
pub fn anchor_park_source<P, Delay, Wake>(
    source_stop: Result<(), PhaseBError<Delay, Wake>>,
    original_generation: Option<u64>,
    source_generation: u64,
    closed_launch: Option<P>,
) -> AnchorPark<PhaseBError<Delay, Wake>> {
    match source_stop {
        Ok(()) if original_generation == Some(source_generation) => AnchorPark::KeepOriginal,
        Ok(()) => AnchorPark::ParkSource,
        Err(error @ PhaseBError::CustodyLost) => AnchorPark::Refuse(error),
        Err(_) if closed_launch.is_some() => AnchorPark::SuspendAnchor,
        Err(error) => AnchorPark::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParkDecision<P, E> {
    Park(P),
    Yield,
    Refuse(E),
}

// Rule — Only the still-retained reservation authorizes parking with the exact observed predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures park_decision_result(predecessor, reservation, decision)))]
pub fn park_decision<P, E>(predecessor: P, reservation: Result<bool, E>) -> ParkDecision<P, E> {
    match reservation {
        Ok(true) => ParkDecision::Park(predecessor),
        Ok(false) => ParkDecision::Yield,
        Err(error) => ParkDecision::Refuse(error),
    }
}
