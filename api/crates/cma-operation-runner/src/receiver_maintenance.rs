//! Decisions for receiver maintenance.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("receiver_maintenance_spec.rs");

/// One action performed by the receiver maintenance caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverMaintenanceStep {
    ServiceRetirements,
    PollAcquisitions,
    RetireInactive,
    RetryContained,
    ClearCompletedTimings,
    RecoverUnconfirmed,
    MaintainHandoffs,
}

/// The policy selects a single service pass or a sequence of legacy actions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverMaintenancePlan {
    Contained(ReceiverMaintenanceStep),
    Legacy([ReceiverMaintenanceStep; 6]),
}

// Rule — Containment mode services retirements alone. The legacy pass orders acquisition polling, inactive retirement, contained retry, cleanup of completed timing entries, recovery of unconfirmed retirements, then handoffs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_maintenance_plan_result(contains_failures, result)))]
pub fn receiver_maintenance_plan(contains_failures: bool) -> ReceiverMaintenancePlan {
    use ReceiverMaintenanceStep::*;

    if contains_failures {
        ReceiverMaintenancePlan::Contained(ServiceRetirements)
    } else {
        ReceiverMaintenancePlan::Legacy([
            PollAcquisitions,
            RetireInactive,
            RetryContained,
            ClearCompletedTimings,
            RecoverUnconfirmed,
            MaintainHandoffs,
        ])
    }
}

/// Facts from one Agent record that affect inactive receiver retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceiverRetirementFacts<Stop, Operation> {
    pub status: AgentStatus,
    pub active_turn: Option<u64>,
    pub stop_request: Option<Stop>,
    pub operation: Option<Operation>,
    pub cleanup_count: usize,
}

// Rule — Stopped, failed, and deleted Agents may retire their receiver only with no admitted turn, stop request, operation lease, or cleanup debt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inactive_retirement_result(facts, result)))]
pub fn inactive_retirement_eligible<Stop, Operation>(
    facts: ReceiverRetirementFacts<Stop, Operation>,
) -> bool {
    matches!(
        facts.status,
        AgentStatus::Stopped | AgentStatus::Failed | AgentStatus::Deleted
    ) && facts.active_turn.is_none()
        && facts.stop_request.is_none()
        && facts.operation.is_none()
        && facts.cleanup_count == 0
}

// Rule — Any active local work or an admitted Agent turn blocks cooperative handoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cooperative_handoff_blocked_result(active_work_count, active_turn, result)))]
pub fn cooperative_handoff_blocked(active_work_count: usize, active_turn: Option<u64>) -> bool {
    active_work_count != 0 || active_turn.is_some()
}

/// Evidence from refreshing the membership view used for receiver routing.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MembershipRefresh<Failure> {
    Confirmed,
    Unconfirmed,
    Unavailable,
    Stale { draining: bool },
    Failed(Failure),
}

/// What the renewal caller does after reading the latest membership evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MembershipRefreshAction<Failure> {
    ClearRetry,
    RetryAfterMs(u64),
    Stop,
    Stale,
    Fail(Failure),
}

// Rule — A confirmed view clears retry. An unconfirmed or unavailable view is retried after 250 ms. Stale stops during drain and fails otherwise. Other failures retain their error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures membership_refresh_result(evidence, result)))]
pub fn membership_refresh_action<Failure>(
    evidence: MembershipRefresh<Failure>,
) -> MembershipRefreshAction<Failure> {
    match evidence {
        MembershipRefresh::Confirmed => MembershipRefreshAction::ClearRetry,
        MembershipRefresh::Unconfirmed | MembershipRefresh::Unavailable => {
            MembershipRefreshAction::RetryAfterMs(250)
        }
        MembershipRefresh::Stale { draining: true } => MembershipRefreshAction::Stop,
        MembershipRefresh::Stale { draining: false } => MembershipRefreshAction::Stale,
        MembershipRefresh::Failed(error) => MembershipRefreshAction::Fail(error),
    }
}
