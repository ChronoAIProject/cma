use cma_sandbox_ops::agent_worker::capacity_reconnect_rules::*;

verus! {

pub fn check_capacity_reconnect_plan_rule(revision: u64, accepted: u64) {
    let ordinary = capacity_reconnect_plan::<u64>(CapacityReconnectEvidence::Ordinary { expected_revision: revision });
    assert(ordinary == CapacityReconnectPlan::Return(ReconnectAction::Ordinary { expected_revision: revision })); // checks capacity_reconnect_plan_rule with check_capacity_reconnect_plan_rule in capacity_reconnect::only_completed_carrier_calls_recovery_with_the_same_request
    let request = capacity_reconnect_plan(CapacityReconnectEvidence::Completed(accepted));
    assert(request == CapacityReconnectPlan::ConfirmAccepted(accepted));
    let deferred = capacity_reconnect_plan::<u64>(CapacityReconnectEvidence::Deferred);
    assert(deferred == CapacityReconnectPlan::Return(ReconnectAction::Deferred));
    let complete = capacity_reconnect_plan(CapacityReconnectEvidence::Completed(11_u64));
    assert(complete == CapacityReconnectPlan::ConfirmAccepted(11));
    let one = capacity_reconnect_plan::<u64>(CapacityReconnectEvidence::Ordinary { expected_revision: 7 });
    assert(one == CapacityReconnectPlan::Return(ReconnectAction::Ordinary { expected_revision: 7 }));
}

pub fn check_capacity_reconnect_completion_rule(reply: CapacityReconnectReply) {
    use CapacityReconnectReply::*;

    let action = capacity_reconnect_completion(reply);
    assert(action == ReconnectAction::Recovered ==> reply == RecordedCompleted); // checks capacity_reconnect_completion_rule with check_capacity_reconnect_completion_rule in capacity_reconnect::only_recorded_completion_reports_recovery
    assert(reply != RecordedCompleted ==> action == ReconnectAction::Deferred);
    assert(reply == RecordedCompleted ==> action == ReconnectAction::Recovered);

    let admitted = capacity_reconnect_completion(RecordedAdmitted);
    let attaching = capacity_reconnect_completion(RecordedAttaching);
    let completed = capacity_reconnect_completion(RecordedCompleted);
    let superseded = capacity_reconnect_completion(RecordedSuperseded);
    let aborted = capacity_reconnect_completion(KnownAbort);
    let unknown = capacity_reconnect_completion(Unknown);
    assert(admitted == ReconnectAction::Deferred);
    assert(attaching == ReconnectAction::Deferred);
    assert(completed == ReconnectAction::Recovered);
    assert(superseded == ReconnectAction::Deferred);
    assert(aborted == ReconnectAction::Deferred);
    assert(unknown == ReconnectAction::Deferred);
}

}
