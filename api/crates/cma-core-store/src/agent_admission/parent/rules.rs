//! What the admission of a new Agent does with the Sandbox above it.
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How the Sandbox advances for its new child.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParentStep {
    /// Raise its revision in the state that it has.
    Raise,
    /// Start its revival first. The revival raises the revision.
    Revive,
}

/// Only a paused Sandbox is revived for its child.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures child_parent_step_rule(status, step)))]
pub fn parent_step(status: SandboxStatus) -> ParentStep {
    match status {
        SandboxStatus::Paused => ParentStep::Revive,
        _ => ParentStep::Raise,
    }
}

/// The owner epoch as the Sandbox row stores it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredEpoch {
    /// The field is missing or Null: no member owned the Sandbox yet.
    Absent,
    Number(i64),
    Other,
}

/// A Sandbox without an owner is revived at epoch zero. A stored epoch must be positive.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures child_revival_epoch_rule(stored, epoch)))]
pub fn child_revival_epoch(stored: StoredEpoch) -> Option<u64> {
    match stored {
        StoredEpoch::Absent => Some(0),
        StoredEpoch::Number(epoch) if epoch > 0 => Some(epoch as u64),
        _ => None,
    }
}
