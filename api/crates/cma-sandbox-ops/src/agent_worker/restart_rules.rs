use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus, WorktreeStatus},
};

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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_parents_rule(sandbox, operation_in_flight, workspace, worktree, result)))]
pub fn restart_parents_ready(
    sandbox: SandboxStatus,
    operation_in_flight: bool,
    workspace: WorkspaceStatus,
    worktree: WorktreeStatus,
) -> bool {
    matches!(sandbox, SandboxStatus::Active)
        && !operation_in_flight
        && matches!(workspace, WorkspaceStatus::Ready)
        && matches!(worktree, WorktreeStatus::Ready)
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartReservationRetry {
    Return,
    ReadStoreClock,
    Wait(u64),
}

// Rule — Only a superseded Deadline reservation observes the Store clock. Retry once after a positive skew of at most two seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_reservation_retry_rule(cause, superseded, deadline_ms, headroom_ms, store_now_ms, result)))]
pub fn restart_reservation_retry(
    cause: cma_operation_runner::fenced_timeout::RollbackCause,
    superseded: bool,
    deadline_ms: i64,
    headroom_ms: i64,
    store_now_ms: Option<i64>,
) -> RestartReservationRetry {
    if !superseded
        || !matches!(
            cause,
            cma_operation_runner::fenced_timeout::RollbackCause::Deadline
        )
    {
        return RestartReservationRetry::Return;
    }
    let Some(store_now_ms) = store_now_ms else {
        return RestartReservationRetry::ReadStoreClock;
    };
    let cutoff = restart_cutoff_ms(deadline_ms, headroom_ms);
    let remaining = restart_remaining_ms(cutoff, store_now_ms);
    if remaining == 0 || remaining > 2_000 {
        RestartReservationRetry::Return
    } else {
        RestartReservationRetry::Wait(remaining + 1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartStopWindow {
    AwaitQuiescence,
    Custody(u64),
    Configured,
}

// Rule — With no remaining custody send no Stop. Otherwise use the smaller of the current custody window and configured timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_stop_window_rule(until_ms, now_ms, configured_ns, result)))]
pub fn restart_stop_window(until_ms: i64, now_ms: i64, configured_ns: u128) -> RestartStopWindow {
    let remaining_ms = restart_remaining_ms(until_ms, now_ms);
    if remaining_ms == 0 {
        RestartStopWindow::AwaitQuiescence
    } else if remaining_ms as u128 * 1_000_000 <= configured_ns {
        RestartStopWindow::Custody(remaining_ms)
    } else {
        RestartStopWindow::Configured
    }
}

// Rule — Resolve the actual Store reservation. Keep the committed lease, including its absence, and both custody refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_rollback_reservation_rule(observed, result)))]
pub fn restart_rollback_reservation<L>(
    observed: cma_operation_runner::fenced_timeout::Confirmed<Option<L>>,
) -> Result<Option<L>, cma_operation_runner::fenced_timeout::Outcome> {
    use cma_operation_runner::fenced_timeout::{Confirmed, Outcome};

    match observed {
        Confirmed::Applied(lease) | Confirmed::Replayed(lease) => Ok(lease),
        Confirmed::Superseded => Err(Outcome::Superseded),
        Confirmed::StaleFence => Err(Outcome::StaleFence),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RestartRollbackStop<Receipt, Error> {
    Validate(Receipt),
    StaleFence,
    Pending(Option<Error>),
}

// Rule — Take only an accepted receipt to validation. A stale fence ends custody and a timeout or other refusal keeps rollback pending.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_rollback_stop_result_rule(observed, result)))]
pub fn restart_rollback_stop_result<Receipt, Error>(
    observed: Option<Result<Receipt, Option<Error>>>,
) -> RestartRollbackStop<Receipt, Error> {
    match observed {
        Some(Ok(receipt)) => RestartRollbackStop::Validate(receipt),
        Some(Err(None)) => RestartRollbackStop::StaleFence,
        Some(Err(error)) => RestartRollbackStop::Pending(error),
        None => RestartRollbackStop::Pending(None),
    }
}
