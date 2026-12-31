use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_fences_spec.rs");

/// Advance both Agent write fences together, in operation and ordinary work order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_fences_result(operation, work, result)))]
pub fn advance_pause_fences(operation: u64, work: u64) -> Option<(u64, u64)> {
    Some((operation.checked_add(1)?, work.checked_add(1)?))
}

/// Rule — Only an Active Sandbox entering Pausing creates a new parked cohort.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cohort_starts_rule(prior, proposed, result)))]
pub fn pause_cohort_starts(prior: SandboxStatus, proposed: SandboxStatus) -> bool {
    matches!(prior, SandboxStatus::Active) && matches!(proposed, SandboxStatus::Pausing)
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
