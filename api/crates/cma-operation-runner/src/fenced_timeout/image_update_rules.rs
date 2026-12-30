//! Decisions preceding the forward image-update boot.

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
