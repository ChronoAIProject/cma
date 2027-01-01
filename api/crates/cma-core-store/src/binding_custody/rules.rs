//! When a binding may change or remove the credentials of its Sandbox.

use cma_kit_mongo::guarded::TransitionOutcome;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the fence of a binding has found so far.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingFence {
    /// The expected revision is gone.
    Changed,
    /// The expected revision was counted up. Its row is not compared yet.
    Counted,
    OtherIdentity,
    Held,
}

// Rule — A binding is fenced when exactly its expected revision was counted up and its row is still the same binding.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures binding_fence_rule(matched, same, fence)))]
pub fn binding_fence(matched: u64, same: Option<bool>) -> BindingFence {
    if matched != 1 {
        return BindingFence::Changed;
    }
    match same {
        None => BindingFence::Counted,
        Some(false) => BindingFence::OtherIdentity,
        Some(true) => BindingFence::Held,
    }
}

/// The stored Sandbox of a removal beside the binding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RemovedSandbox<'a> {
    /// Each pair names the stored Sandbox first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub status: SandboxStatus,
}

// Rule — The credentials of a Sandbox may go when no row is left, or when the row that was read is this Sandbox, has the binding's owner and is retired.
#[cfg_attr(verus_keep_ghost, verus_spec(removed => ensures binding_sandbox_removed_rule(row, removed)))]
pub fn binding_sandbox_removed(row: Option<RemovedSandbox<'_>>) -> bool {
    match row {
        None => true,
        Some(row) => {
            row.sandboxes.0 == row.sandboxes.1
                && row.owners.0 == row.owners.1
                && matches!(row.status, SandboxStatus::Retired)
        }
    }
}

/// The runtime that a stored Sandbox records for a rotation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RotatedSandbox {
    pub status: SandboxStatus,
    /// The generation of the live runtime, when one is recorded.
    pub live: Option<u64>,
    /// The highest generation that the Sandbox has used.
    pub retained: u64,
    /// The stored column that the write is guarded by. Another type counts as missing.
    pub stored: Option<i64>,
}

/// The generation that guards the write of a rotation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotationGeneration {
    Captured(u64),
    /// The Sandbox has no runtime whose credential could be rotated.
    Refused,
    /// The stored column is missing, negative or of another type.
    Unreadable,
    /// The stored column names another generation.
    Inconsistent,
}

// Rule — A rotation writes under the live generation of an active Sandbox or the highest one of a paused Sandbox, and only when the stored column is the same.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures rotation_generation_rule(sandbox, answer)))]
pub fn rotation_generation(sandbox: RotatedSandbox) -> RotationGeneration {
    let expected = match sandbox.status {
        SandboxStatus::Active => match sandbox.live {
            Some(generation) if generation > 0 => generation,
            _ => return RotationGeneration::Refused,
        },
        // No live receiver is changed. The paused Sandbox uses its credential on revival.
        SandboxStatus::Paused => sandbox.retained,
        _ => return RotationGeneration::Refused,
    };
    match sandbox.stored {
        Some(stored) if stored >= 0 => {
            if stored as u64 == expected {
                RotationGeneration::Captured(expected)
            } else {
                RotationGeneration::Inconsistent
            }
        }
        _ => RotationGeneration::Unreadable,
    }
}

// Rule — A rotation stands only when the guarded write of its Sandbox applied and, once the binding was written too, exactly one binding matched.
#[cfg_attr(verus_keep_ghost, verus_spec(stands => ensures rotation_written_rule(sandbox, binding, stands)))]
pub fn rotation_written(sandbox: TransitionOutcome, binding: Option<u64>) -> bool {
    match sandbox {
        TransitionOutcome::Applied => match binding {
            Some(matched) => matched == 1,
            None => true,
        },
        TransitionOutcome::StaleFence | TransitionOutcome::Superseded => false,
    }
}

// Rule — A binding changes only on a confirmed commit of its own transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures binding_commit_confirmed_rule(outcome, confirmed)))]
pub fn binding_commit_confirmed<E>(outcome: &CommitResolution<E>) -> bool {
    matches!(outcome, CommitResolution::Committed)
}
