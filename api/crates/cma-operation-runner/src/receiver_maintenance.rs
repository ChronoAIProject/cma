//! Decisions for receiver maintenance.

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
pub struct ReceiverRetirementFacts {
    pub terminal: bool,
    pub active_turn: bool,
    pub stop_requested: bool,
    pub operation_pending: bool,
    pub cleanup_pending: bool,
}

// Rule — A terminal Agent can retire its receiver only with no live turn, requested stop, operation lease, or cleanup debt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inactive_retirement_result(facts, result)))]
pub fn inactive_retirement_eligible(facts: ReceiverRetirementFacts) -> bool {
    facts.terminal
        && !facts.active_turn
        && !facts.stop_requested
        && !facts.operation_pending
        && !facts.cleanup_pending
}

// Rule — Existing local work or an admitted Agent turn blocks cooperative handoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cooperative_handoff_blocked_result(authority_busy, active_turn, result)))]
pub fn cooperative_handoff_blocked(authority_busy: bool, active_turn: bool) -> bool {
    authority_busy || active_turn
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
