//! Decisions for receiver maintenance.

use cma_sandbox_domain::{ownership::OwnershipError, status::AgentStatus};
use std::future::Future;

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

// Pass state through each future so the spawned renewal task can require Send.
// formal: blocked — Await the plan from receiver_maintenance_plan one step at a time and propagate the first error. | receiver_maintenance::receiver_maintenance_awaits_steps_in_order
pub async fn run_receiver_maintenance<State, Work>(
    contains_failures: bool,
    mut state: State,
    mut perform: impl FnMut(State, ReceiverMaintenanceStep) -> Work + Send,
) -> Result<(), OwnershipError>
where
    State: Send,
    Work: Future<Output = Result<State, OwnershipError>> + Send,
{
    let steps = match receiver_maintenance_plan(contains_failures) {
        ReceiverMaintenancePlan::Contained(step) => return perform(state, step).await.map(drop),
        ReceiverMaintenancePlan::Legacy(steps) => steps,
    };
    for step in steps {
        state = perform(state, step).await?;
    }
    Ok(())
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

/// Rule — Skip a failed observation. Confirmed absence counts toward retirement. A present Agent follows inactive retirement eligibility.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inactive_retirement_observation_result(observed, result)))]
pub fn inactive_retirement_observation<Stop, Operation>(
    observed: Result<Option<ReceiverRetirementFacts<Stop, Operation>>, ()>,
) -> Option<bool> {
    match observed {
        Err(()) => None,
        Ok(None) => Some(true),
        Ok(Some(facts)) => Some(inactive_retirement_eligible(facts)),
    }
}

// Rule — Any active local work or an admitted Agent turn blocks cooperative handoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cooperative_handoff_blocked_result(active_work_count, active_turn, result)))]
pub fn cooperative_handoff_blocked(active_work_count: usize, active_turn: Option<u64>) -> bool {
    active_work_count != 0 || active_turn.is_some()
}

/// Rule — Only an unavailable store result needs a membership-expiry sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_failure_needs_expiry_result(error, result)))]
pub fn maintenance_failure_needs_expiry(error: &OwnershipError) -> bool {
    matches!(error, OwnershipError::Unavailable(_))
}

/// Rule — Expired membership turns an unavailable store result into stale authority. Preserve every other error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_failure_after_expiry_result(&error, expired, &result)))]
pub fn maintenance_failure_after_expiry(error: OwnershipError, expired: bool) -> OwnershipError {
    if expired && matches!(error, OwnershipError::Unavailable(_)) {
        OwnershipError::Stale
    } else {
        error
    }
}

// formal: blocked — Sample the caller's membership clock only when maintenance_failure_needs_expiry requests it, then apply maintenance_failure_after_expiry. | receiver_maintenance::maintenance_failure_samples_expiry_only_for_unavailability
pub fn observe_maintenance_failure(
    error: OwnershipError,
    membership_expired: impl FnOnce() -> bool,
) -> OwnershipError {
    if maintenance_failure_needs_expiry(&error) {
        maintenance_failure_after_expiry(error, membership_expired())
    } else {
        error
    }
}

/// Rule — Only a stale ownership-maintenance or membership-view failure can be attributed to expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_failure_checks_expiry_result(phase, error, result)))]
pub fn renewal_failure_checks_expiry(phase: &str, error: &OwnershipError) -> bool {
    (phase == "ownership_maintenance" || phase == "membership_view")
        && matches!(error, OwnershipError::Stale)
}

// formal: blocked — The coordinator supplies its clock observation only when renewal_failure_checks_expiry admits it. | receiver_maintenance::renewal_failure_attributes_expiry_only_to_an_admitted_phase
pub fn observe_renewal_failure_expiry(
    phase: &str,
    error: &OwnershipError,
    membership_expired: impl FnOnce() -> bool,
) -> bool {
    renewal_failure_checks_expiry(phase, error) && membership_expired()
}

/// Ordered observations needed to recover an unconfirmed receiver retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnconfirmedRetirementCheck {
    Retiring,
    Cancelled,
    Current,
    Unpublished,
    Contained,
}

/// Rule — Recovery requires retirement and excludes cancellation, current ownership, unpublished ownership and containment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unconfirmed_retirement_check_result(check, observed, result)))]
pub fn unconfirmed_retirement_allows(check: UnconfirmedRetirementCheck, observed: bool) -> bool {
    match check {
        UnconfirmedRetirementCheck::Retiring => observed,
        UnconfirmedRetirementCheck::Cancelled
        | UnconfirmedRetirementCheck::Current
        | UnconfirmedRetirementCheck::Unpublished
        | UnconfirmedRetirementCheck::Contained => !observed,
    }
}

// formal: blocked — Read the caller's authority and containment through its observation callback. Stop at the first refusal from unconfirmed_retirement_allows. | receiver_maintenance::unconfirmed_retirement_reads_only_the_admitted_prefix
pub fn admit_unconfirmed_retirement(mut observe: impl FnMut(UnconfirmedRetirementCheck) -> bool) -> bool {
    use UnconfirmedRetirementCheck::*;

    [Retiring, Cancelled, Current, Unpublished, Contained]
        .into_iter()
        .all(|check| unconfirmed_retirement_allows(check, observe(check)))
}

/// How to continue from a classified receiver handoff result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiverHandoffAction<Failure> {
    ReturnStatus(bool),
    RecheckCancelled(Failure),
    ReturnError(Failure),
}

/// Rule — Only a failed handoff with observed cancellation requests a durable custody read. Preserve the original result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_handoff_action_result(&observed, cancelled, &result)))]
pub fn receiver_handoff_action<Failure>(
    observed: Result<bool, Failure>,
    cancelled: bool,
) -> ReceiverHandoffAction<Failure> {
    match observed {
        Ok(complete) => ReceiverHandoffAction::ReturnStatus(complete),
        Err(error) if cancelled => ReceiverHandoffAction::RecheckCancelled(error),
        Err(error) => ReceiverHandoffAction::ReturnError(error),
    }
}

// formal: blocked — Sample the caller's cancellation watch after a failed handoff, then apply receiver_handoff_action to the original result. | receiver_maintenance::receiver_handoff_samples_cancellation_only_after_failure
pub fn observe_receiver_handoff<Failure>(
    observed: Result<bool, Failure>,
    receiver_cancelled: impl FnOnce() -> bool,
) -> ReceiverHandoffAction<Failure> {
    let cancelled = observed.is_err() && receiver_cancelled();
    receiver_handoff_action(observed, cancelled)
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
