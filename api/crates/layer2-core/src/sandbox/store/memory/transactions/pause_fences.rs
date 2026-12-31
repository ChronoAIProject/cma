use cma_operation_runner::fenced_timeout::revive_rules::ForwardPublication;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

use super::pause_logs::pause_log_tail;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_fences_spec.rs");

/// Advance both Agent write fences together, in operation and ordinary work order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_fences_result(operation, work, result)))]
pub fn advance_pause_fences(operation: u64, work: u64) -> Option<(u64, u64)> {
    Some((operation.checked_add(1)?, work.checked_add(1)?))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseParkingGuard {
    TailMismatch,
    FenceOverflow,
    Stage {
        tail: u64,
        operation_fence: u64,
        work_fence: u64,
    },
}

/// Check the original journal tail before reserving either Agent write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_parking_guard_rule(observed, recorded, operation, work, result)))]
pub fn pause_parking_guard(
    observed: Option<u64>,
    recorded: u64,
    operation: u64,
    work: u64,
) -> PauseParkingGuard {
    let Some(tail) = pause_log_tail(observed, recorded) else {
        return PauseParkingGuard::TailMismatch;
    };
    let Some((operation_fence, work_fence)) = advance_pause_fences(operation, work) else {
        return PauseParkingGuard::FenceOverflow;
    };
    PauseParkingGuard::Stage {
        tail,
        operation_fence,
        work_fence,
    }
}

/// Use the same original status and Paused destination for the write and both journals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_parking_status_rule(prior, result)))]
pub fn pause_parking_status(prior: AgentStatus) -> (AgentStatus, AgentStatus) {
    (prior, AgentStatus::Paused)
}

/// Select the legacy mutation path or the numbered operation path.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryLifecycleWriteMode {
    Ordinary,
    Numbered,
}

/// A numbered admission keeps custody even at the ordinary mutation entry point.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_lifecycle_publication_rule(mode, admitted_pause, publication, result)))]
pub fn memory_lifecycle_publication(
    mode: MemoryLifecycleWriteMode,
    admitted_pause: bool,
    publication: Option<ForwardPublication>,
) -> Option<ForwardPublication> {
    if matches!(mode, MemoryLifecycleWriteMode::Numbered) {
        return publication;
    }
    match publication {
        Some(ForwardPublication::Pause) if admitted_pause => Some(ForwardPublication::Pause),
        _ => None,
    }
}

/// Rule — Only numbered admission of an Active Sandbox into Pausing creates a parked cohort.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cohort_starts_rule(mode, prior, proposed, result)))]
pub fn pause_cohort_starts(
    mode: MemoryLifecycleWriteMode,
    prior: SandboxStatus,
    proposed: SandboxStatus,
) -> bool {
    matches!(mode, MemoryLifecycleWriteMode::Numbered)
        && matches!(prior, SandboxStatus::Active)
        && matches!(proposed, SandboxStatus::Pausing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseCohortAgent {
    Unchanged,
    FenceOverflow,
    Parked(u64),
}

/// Rule — Record only a newly Paused Agent, using the successor of its actual operation fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cohort_agent_rule(prior, proposed, fence, result)))]
pub fn pause_cohort_agent(
    prior: AgentStatus,
    proposed: AgentStatus,
    fence: u64,
) -> PauseCohortAgent {
    if matches!(prior, AgentStatus::Paused) || !matches!(proposed, AgentStatus::Paused) {
        return PauseCohortAgent::Unchanged;
    }
    match fence.checked_add(1) {
        Some(next) => PauseCohortAgent::Parked(next),
        None => PauseCohortAgent::FenceOverflow,
    }
}

#[cfg(test)]
#[test]
fn pause_fence_advancement_keeps_independent_fields_and_refuses_overflow() {
    assert_eq!(advance_pause_fences(8, 23), Some((9, 24)));
    assert_eq!(advance_pause_fences(u64::MAX - 1, 0), Some((u64::MAX, 1)));
    assert_eq!(advance_pause_fences(u64::MAX, 0), None);
    assert_eq!(advance_pause_fences(0, u64::MAX), None);
}
