use cma_operation_runner::receiver_maintenance::*;
use cma_sandbox_domain::{ownership::OwnershipError, status::AgentStatus};

verus! {

pub fn check_receiver_maintenance_plan(contains_failures: bool) {
    use ReceiverMaintenanceStep::*;

    let legacy = receiver_maintenance_plan(false);
    assert(legacy matches ReceiverMaintenancePlan::Legacy(steps) && steps@[2] == RetryContained && steps@[3] == ClearCompletedTimings); // checks receiver_maintenance_plan_result with check_receiver_maintenance_plan in receiver_maintenance::receiver_maintenance_plan_uses_policy_and_preserves_order
    assert(legacy matches ReceiverMaintenancePlan::Legacy(steps)
        && steps@[0] == PollAcquisitions && steps@[1] == RetireInactive
        && steps@[4] == RecoverUnconfirmed && steps@[5] == MaintainHandoffs);
    let contained = receiver_maintenance_plan(true);
    assert(contained == ReceiverMaintenancePlan::Contained(ServiceRetirements));
    let selected = receiver_maintenance_plan(contains_failures);
    assert(selected is Contained <==> contains_failures);
    assert(selected is Legacy <==> !contains_failures);
}

pub fn check_inactive_retirement(facts: ReceiverRetirementFacts<u8, u8>) {
    let free = ReceiverRetirementFacts::<u8, u8> {
        status: AgentStatus::Failed, active_turn: None, stop_request: None,
        operation: None, cleanup_count: 0,
    };
    let with_debt = inactive_retirement_eligible(ReceiverRetirementFacts { cleanup_count: 1, ..free });
    assert(!with_debt); // checks inactive_retirement_result with check_inactive_retirement in receiver_maintenance::inactive_retirement_requires_terminal_status_and_no_work
    let eligible = inactive_retirement_eligible(free);
    assert(eligible);
    let result = inactive_retirement_eligible(facts);
    assert(result ==> facts.status is Stopped || facts.status is Failed || facts.status is Deleted);
    assert(facts.active_turn is Some || facts.stop_request is Some || facts.operation is Some || facts.cleanup_count > 0 ==> !result);
}

pub fn check_inactive_retirement_observation(facts: ReceiverRetirementFacts<u8, u8>) {
    let absent = inactive_retirement_observation::<u8, u8>(Ok(None));
    assert(absent == Some(true));
    let unreadable = inactive_retirement_observation::<u8, u8>(Err(()));
    assert(unreadable.is_none()); // checks inactive_retirement_observation_result with check_inactive_retirement_observation in receiver_maintenance::inactive_retirement_distinguishes_absence_from_read_failure
    let present = inactive_retirement_observation(Ok(Some(facts)));
    assert(present == Some((facts.status is Stopped || facts.status is Failed || facts.status is Deleted)
        && facts.active_turn is None && facts.stop_request is None && facts.operation is None
        && facts.cleanup_count == 0));
}

pub fn check_cooperative_handoff(active: usize, turn: Option<u64>) {
    let own_work = cooperative_handoff_blocked(1, None);
    assert(own_work); // checks cooperative_handoff_blocked_result with check_cooperative_handoff in receiver_maintenance::cooperative_handoff_waits_for_both_work_sources
    let admitted_turn = cooperative_handoff_blocked(0, Some(7));
    assert(admitted_turn);
    let idle = cooperative_handoff_blocked(0, None);
    assert(!idle);
    let blocked = cooperative_handoff_blocked(active, turn);
    assert(blocked <==> active > 0 || turn is Some);
}

pub fn check_maintenance_failure_needs_expiry(error: &OwnershipError) {
    let sample = maintenance_failure_needs_expiry(error);
    assert(sample <==> *error is Unavailable); // checks maintenance_failure_needs_expiry_result with check_maintenance_failure_needs_expiry in receiver_maintenance::maintenance_failure_samples_expiry_only_for_unavailability
    let stale = maintenance_failure_needs_expiry(&OwnershipError::Stale);
    assert(!stale);
}

pub fn check_maintenance_failure_after_expiry(error: OwnershipError, expired: bool, detail: String) {
    let ghost original = error;
    let reported = maintenance_failure_after_expiry(error, expired);
    assert(reported == if expired && original is Unavailable { OwnershipError::Stale } else { original }); // checks maintenance_failure_after_expiry_result with check_maintenance_failure_after_expiry in receiver_maintenance::maintenance_failure_samples_expiry_only_for_unavailability
    let ghost expected_detail = detail;
    let live = maintenance_failure_after_expiry(OwnershipError::Unavailable(detail), false);
    assert(live == OwnershipError::Unavailable(expected_detail));
    let incompatible = maintenance_failure_after_expiry(OwnershipError::IncompatibleProtocol, true);
    assert(incompatible == OwnershipError::IncompatibleProtocol);
}

pub fn check_renewal_failure_checks_expiry(phase: &str, error: &OwnershipError) {
    let decision = renewal_failure_checks_expiry(phase, error);
    assert(decision <==> *error is Stale && (phase@ == "ownership_maintenance"@ || phase@ == "membership_view"@)); // checks renewal_failure_checks_expiry_result with check_renewal_failure_checks_expiry in receiver_maintenance::renewal_failure_attributes_expiry_only_to_an_admitted_phase
    let maintenance = renewal_failure_checks_expiry("ownership_maintenance", &OwnershipError::Stale);
    assert(maintenance);
    let housekeeping = renewal_failure_checks_expiry("receiver_housekeeping", &OwnershipError::Stale);
    assert(!housekeeping);
}

pub fn check_unconfirmed_retirement(check: UnconfirmedRetirementCheck, observed: bool) {
    let allow = unconfirmed_retirement_allows(check, observed);
    assert(allow <==> observed == (check is Retiring)); // checks unconfirmed_retirement_check_result with check_unconfirmed_retirement in receiver_maintenance::unconfirmed_retirement_reads_only_the_admitted_prefix
    let current = unconfirmed_retirement_allows(UnconfirmedRetirementCheck::Current, true);
    assert(!current);
    let contained = unconfirmed_retirement_allows(UnconfirmedRetirementCheck::Contained, false);
    assert(contained);
}

pub fn check_receiver_handoff_action(input: Result<bool, u64>, cancelled: bool) {
    let ghost original = input;
    let action = receiver_handoff_action(input, cancelled);
    assert(action == match original { Ok(done) => ReceiverHandoffAction::ReturnStatus(done), Err(error) if cancelled => ReceiverHandoffAction::RecheckCancelled(error), Err(error) => ReceiverHandoffAction::ReturnError(error) }); // checks receiver_handoff_action_result with check_receiver_handoff_action in receiver_maintenance::receiver_handoff_samples_cancellation_only_after_failure
    let deferred = receiver_handoff_action::<u64>(Ok(false), true);
    assert(deferred == ReceiverHandoffAction::ReturnStatus(false));
    let cancelled = receiver_handoff_action(Err(13_u64), true);
    assert(cancelled == ReceiverHandoffAction::RecheckCancelled(13));
}

pub fn check_membership_refresh<Failure>(evidence: MembershipRefresh<Failure>) {
    let retry = membership_refresh_action::<u8>(MembershipRefresh::Unavailable);
    assert(retry == MembershipRefreshAction::RetryAfterMs(250)); // checks membership_refresh_result with check_membership_refresh in receiver_maintenance::membership_refresh_distinguishes_retry_drain_and_failure
    let stale = membership_refresh_action::<u8>(MembershipRefresh::Stale { draining: false });
    assert(stale is Stale);
    let draining = membership_refresh_action::<u8>(MembershipRefresh::Stale { draining: true });
    assert(draining is Stop);
    let confirmed = membership_refresh_action::<u8>(MembershipRefresh::Confirmed);
    assert(confirmed is ClearRetry);
    let next = membership_refresh_action(evidence);
    assert(next matches MembershipRefreshAction::RetryAfterMs(ms) ==>
        ms == 250 && (evidence is Unconfirmed || evidence is Unavailable));
    assert(next matches MembershipRefreshAction::Fail(error) ==>
        (evidence matches MembershipRefresh::Failed(observed) && observed == error));
}

}
