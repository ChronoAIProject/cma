//! Parent write acknowledgement and the fallback observation for a child obligation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FenceObservation {
    WriteMatched(u64),
    ParentPresent(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FenceStep {
    Allow,
    ReadParent,
    Refuse,
}

/// A single fenced write permits publication. Any other count requires a parent read.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures child_fence_step_rule(observation, step)))]
pub fn child_fence_step(observation: FenceObservation) -> FenceStep {
    match observation {
        FenceObservation::WriteMatched(1) | FenceObservation::ParentPresent(false) => {
            FenceStep::Allow
        }
        FenceObservation::WriteMatched(_) => FenceStep::ReadParent,
        FenceObservation::ParentPresent(true) => FenceStep::Refuse,
    }
}
