use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ownership_pacing_rules_spec.rs");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnershipFinishPlan {
    DetachThenHandoff,
    DetachThenBackgroundHandoff,
}

// Rule — CLAUDE.md §5, The database is the only authority. Work in progress retains its current owner. A settled missing/stopped/deleted Agent may hand off after detachment, and Failed owns background finality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_finish_rule(observed, result)))]
pub fn ownership_finish_plan(observed: Option<AgentStatus>) -> Option<OwnershipFinishPlan> {
    match observed {
        Some(AgentStatus::Failed) => Some(OwnershipFinishPlan::DetachThenBackgroundHandoff),
        None | Some(AgentStatus::Stopped | AgentStatus::Deleted) => {
            Some(OwnershipFinishPlan::DetachThenHandoff)
        }
        Some(_) => None,
    }
}

// Rule — A deferred background retry applies to starting, ready, working or approval-waiting Agents with neither Stop nor Delete intent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_defer_rule(observed, result)))]
pub fn allows_background_ownership_delay(observed: Option<(AgentStatus, bool, bool)>) -> bool {
    matches!(
        observed,
        Some((
            AgentStatus::Starting | AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval,
            false,
            false,
        ))
    )
}
