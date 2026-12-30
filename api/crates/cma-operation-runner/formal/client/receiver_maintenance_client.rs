use cma_operation_runner::receiver_maintenance::*;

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

pub fn check_inactive_retirement(facts: ReceiverRetirementFacts) {
    let free = ReceiverRetirementFacts {
        terminal: true, active_turn: false, stop_requested: false,
        operation_pending: false, cleanup_pending: false,
    };
    let with_debt = inactive_retirement_eligible(ReceiverRetirementFacts { cleanup_pending: true, ..free });
    assert(!with_debt); // checks inactive_retirement_result with check_inactive_retirement in receiver_maintenance::inactive_retirement_requires_terminal_status_and_no_work
    let eligible = inactive_retirement_eligible(free);
    assert(eligible);
    let result = inactive_retirement_eligible(facts);
    assert(result ==> facts.terminal);
    assert(facts.active_turn || facts.stop_requested || facts.operation_pending || facts.cleanup_pending ==> !result);
}

pub fn check_cooperative_handoff(authority_busy: bool, active_turn: bool) {
    let own_work = cooperative_handoff_blocked(true, false);
    assert(own_work); // checks cooperative_handoff_blocked_result with check_cooperative_handoff in receiver_maintenance::cooperative_handoff_waits_for_both_work_sources
    let admitted_turn = cooperative_handoff_blocked(false, true);
    assert(admitted_turn);
    let idle = cooperative_handoff_blocked(false, false);
    assert(!idle);
    let blocked = cooperative_handoff_blocked(authority_busy, active_turn);
    assert(authority_busy ==> blocked);
    assert(active_turn ==> blocked);
    assert(blocked ==> authority_busy || active_turn);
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
