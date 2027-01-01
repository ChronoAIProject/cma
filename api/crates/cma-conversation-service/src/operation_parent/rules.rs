//! Agent command admission must use the parent that supplied the admission guard.

use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only the same Sandbox and owner can supply a parent for an Agent operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_parent_identity_rule(sandbox, owner, parent, result)))]
pub fn operation_parent_identity(sandbox: &str, owner: &str, parent: Option<(&str, &str)>) -> bool {
    match parent {
        Some((id, subject)) => sandbox == id && owner == subject,
        None => false,
    }
}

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
