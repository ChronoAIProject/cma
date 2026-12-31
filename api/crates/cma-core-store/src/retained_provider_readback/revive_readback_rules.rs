//! Decide which retained operation row a readback may use.

use cma_sandbox_domain::{status::WorktreeStatus, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("revive_readback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedReadGuard {
    Refused,
    BeforeDeadline,
    PhaseOnly,
}

/// Rule — Only the named Sandbox operation is read, and execution also needs its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures retained_read_guard_rule(is_sandbox, same_kind, phase, guard)))]
pub fn retained_read_guard(
    is_sandbox: bool,
    same_kind: bool,
    phase: OpExecPhase,
) -> RetainedReadGuard {
    if !is_sandbox || !same_kind {
        return RetainedReadGuard::Refused;
    }
    match phase {
        OpExecPhase::Executing => RetainedReadGuard::BeforeDeadline,
        OpExecPhase::FencingRollback => RetainedReadGuard::PhaseOnly,
    }
}

/// Rule — The snapshot must hold exactly the generation that the operation admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(pinned => ensures revive_generation_pinned_rule(high_water, admitted, pinned)))]
pub fn revive_generation_pinned(high_water: u64, admitted: u64) -> bool {
    high_water == admitted
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReopenDeletions<T> {
    Dispatched(T),
    Pending,
}

/// Rule — A dispatched batch keeps its own deletions, whatever was queued later.
#[cfg_attr(verus_keep_ghost, verus_spec(deletions => ensures reopen_deletions_rule(dispatched, deletions)))]
pub fn reopen_deletions<T>(dispatched: Option<T>) -> ReopenDeletions<T> {
    match dispatched {
        Some(batch) => ReopenDeletions::Dispatched(batch),
        None => ReopenDeletions::Pending,
    }
}

/// Rule — An Agent reopens only in a ready Worktree that names it.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures revive_slot_ready_rule(status, worktree_agent, agent, ready)))]
pub fn revive_slot_ready(
    status: WorktreeStatus,
    worktree_agent: Option<&str>,
    agent: &str,
) -> bool {
    matches!(status, WorktreeStatus::Ready)
        && matches!(worktree_agent, Some(owner) if owner == agent)
}
