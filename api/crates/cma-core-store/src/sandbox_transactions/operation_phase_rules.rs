//! Decide what the fence of one Sandbox operation admits.

use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_operation_runner::fenced_timeout::Confirmed;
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
