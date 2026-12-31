use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_rules_spec.rs");

// Rule — CLAUDE.md §5, The database is the only authority. Retain both fences from the executing Restart lease when the original is positive and no later than the current fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_restart_fence_rule(lease, result)))]
pub fn restart_admitted_fences(lease: LeaseObservation<'_>) -> Option<(u64, u64)> {
    if matches!(lease.kind, MajorOpKind::RestartAgent)
        && matches!(lease.phase, OpExecPhase::Executing)
        && lease.origin != 0
        && lease.origin <= lease.fence
    {
        Some((lease.origin, lease.fence))
    } else {
        None
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Reserve the rollback headroom from the absolute deadline, even when the claim has been renewed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_cutoff_rule(deadline_ms, headroom_ms, result)))]
pub fn restart_cutoff_ms(deadline_ms: i64, headroom_ms: i64) -> i64 {
    let cutoff = deadline_ms as i128 - headroom_ms as i128;
    if cutoff < i64::MIN as i128 {
        i64::MIN
    } else if cutoff > i64::MAX as i128 {
        i64::MAX
    } else {
        cutoff as i64
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. No attempt gets time once its cutoff has passed. Preserve the old signed saturation at the upper bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_remaining_rule(cutoff_ms, now_ms, result)))]
pub fn restart_remaining_ms(cutoff_ms: i64, now_ms: i64) -> u64 {
    let remaining = cutoff_ms as i128 - now_ms as i128;
    if remaining <= 0 {
        0
    } else if remaining > i64::MAX as i128 {
        i64::MAX as u64
    } else {
        remaining as u64
    }
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Restart can observe a serving runtime only while all three parents are ready and the Sandbox has no numbered operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_parents_rule(active, operation_in_flight, workspace_ready, worktree_ready, result)))]
pub fn restart_parents_ready(
    active: bool,
    operation_in_flight: bool,
    workspace_ready: bool,
    worktree_ready: bool,
) -> bool {
    active && !operation_in_flight && workspace_ready && worktree_ready
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestartRollbackTarget<'a> {
    pub boot: &'a str,
    pub generation: u64,
    pub worktree_revision: u64,
    pub home: &'a str,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Rollback may stop only the boot, generation, worktree and home in the original Restart source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_rollback_target_rule(target, binding, worktree_revision, home, result)))]
pub fn restart_rollback_target_matches(
    target: RestartRollbackTarget<'_>,
    binding: Option<(Option<&str>, Option<u64>)>,
    worktree_revision: u64,
    home: Option<&str>,
) -> bool {
    let Some((boot, generation)) = binding else {
        return false;
    };
    boot == Some(target.boot)
        && generation == Some(target.generation)
        && worktree_revision == target.worktree_revision
        && home == Some(target.home)
}

// Rule — CLAUDE.md §5, The database is the only authority. A Restart rollback supersedes its original receipt with exactly the next authority fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_stop_fence_rule(current, result)))]
pub fn restart_stop_fence(current: u64) -> Option<u64> {
    current.checked_add(1)
}
