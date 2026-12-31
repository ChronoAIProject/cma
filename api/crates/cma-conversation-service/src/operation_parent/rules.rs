//! Agent command admission must use the parent that supplied the admission guard.

use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParentPlan {
    Checkpoint,
    Conflict,
    Corrupt,
    Queue,
    Enter,
}

// Rule — Checkpoint capture wins. Claimed commands cannot queue behind a changing parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_parent_rule(status, checkpoint, claim, operation, result)))]
pub fn operation_parent<C, T, O>(
    status: SandboxStatus,
    checkpoint: Option<&C>,
    claim: Option<&T>,
    operation: Option<&O>,
) -> ParentPlan {
    if checkpoint.is_some() {
        return ParentPlan::Checkpoint;
    }
    if claim.is_some() && !matches!(status, SandboxStatus::Active) {
        return ParentPlan::Conflict;
    }
    match status {
        SandboxStatus::Active => ParentPlan::Enter,
        SandboxStatus::Paused => ParentPlan::Queue,
        SandboxStatus::Pausing | SandboxStatus::Reviving | SandboxStatus::Rotating => {
            if operation.is_some() {
                ParentPlan::Queue
            } else {
                ParentPlan::Corrupt
            }
        }
        _ => ParentPlan::Conflict,
    }
}
