#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_rules_spec.rs");

// Rule — CLAUDE.md §5, The database is the only authority. Only an executing claim with a representable Unix deadline can send a Workspace effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_effect_deadline_rule(executing, deadline_ms, result)))]
pub fn workspace_effect_deadline(executing: bool, deadline_ms: i64) -> Option<u64> {
    if executing && deadline_ms >= 0 {
        Some(deadline_ms as u64)
    } else {
        None
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Use only the Workspace work fence recorded for the claimant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_claimed_fence_rule(lease, holder, result)))]
pub fn workspace_claimed_fence(lease: Option<(&str, u64)>, holder: &str) -> Option<u64> {
    match lease {
        Some((leased_to, fence)) if leased_to == holder => Some(fence),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceParent<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub active: bool,
    pub profile_bootstrap_ready: bool,
    pub credential_delivered: bool,
    pub capturing_checkpoint: bool,
    pub retirement_pending: bool,
}

// Rule — CLAUDE.md §5, The database is the only authority. Qualify the exact parent with an active or admitted profile runtime before publishing Workspace effects.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_parent_rule(parent, sandbox, owner, result)))]
pub fn workspace_parent_allows(parent: WorkspaceParent<'_>, sandbox: &str, owner: &str) -> bool {
    parent.sandbox_id == sandbox
        && parent.owner == owner
        && (parent.active || parent.profile_bootstrap_ready)
        && parent.credential_delivered
        && !parent.capturing_checkpoint
        && !parent.retirement_pending
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Carry the current positive generation and the original nonempty boot to the runtime request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_runtime_rule(generation, high_water, boot, result)))]
pub fn workspace_runtime_identity(
    generation: Option<u64>,
    high_water: u64,
    boot: Option<&str>,
) -> Option<(u64, &str)> {
    match (generation, boot) {
        (Some(generation), Some(boot))
            if generation > 0 && generation == high_water && !boot.is_empty() =>
        {
            Some((generation, boot))
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentOperation<'a> {
    pub id: &'a str,
    pub fence: u64,
    pub owner: &'a str,
    pub deadline_ms: i64,
}

// Rule — CLAUDE.md §5, The database is the only authority. A renewal may extend expiry without changing the witnessed parent operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_parent_operation_rule(original, current, same_kind_and_phase, result)))]
pub fn workspace_same_parent_operation(
    original: Option<ParentOperation<'_>>,
    current: Option<ParentOperation<'_>>,
    same_kind_and_phase: bool,
) -> bool {
    match (original, current) {
        (None, None) => true,
        (Some(original), Some(current)) => {
            original.id == current.id
                && original.fence == current.fence
                && original.owner == current.owner
                && original.deadline_ms == current.deadline_ms
                && same_kind_and_phase
        }
        _ => false,
    }
}
