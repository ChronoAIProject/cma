verus! {

pub open spec fn receiver_maintenance_plan_result(
    contains_failures: bool, result: ReceiverMaintenancePlan,
) -> bool {
    &&& (result is Contained <==> contains_failures)
    &&& (result matches ReceiverMaintenancePlan::Contained(step) ==>
        step == ReceiverMaintenanceStep::ServiceRetirements)
    &&& (result matches ReceiverMaintenancePlan::Legacy(steps) ==> steps@ == seq![
        ReceiverMaintenanceStep::PollAcquisitions,
        ReceiverMaintenanceStep::RetireInactive,
        ReceiverMaintenanceStep::RetryContained,
        ReceiverMaintenanceStep::ClearCompletedTimings,
        ReceiverMaintenanceStep::RecoverUnconfirmed,
        ReceiverMaintenanceStep::MaintainHandoffs,
    ])
}

pub open spec fn inactive_retirement_result(facts: ReceiverRetirementFacts, result: bool) -> bool {
    !result <==> !facts.terminal || facts.active_turn || facts.stop_requested
        || facts.operation_pending || facts.cleanup_pending
}

pub open spec fn cooperative_handoff_blocked_result(
    authority_busy: bool, active_turn: bool, result: bool,
) -> bool {
    !result <==> !authority_busy && !active_turn
}

pub open spec fn membership_refresh_result<Failure>(
    evidence: MembershipRefresh<Failure>, result: MembershipRefreshAction<Failure>,
) -> bool {
    &&& (result is ClearRetry <==> evidence is Confirmed)
    &&& (result is RetryAfterMs <==> evidence is Unconfirmed || evidence is Unavailable)
    &&& (result matches MembershipRefreshAction::RetryAfterMs(delay) ==> delay == 250)
    &&& (result is Stop <==> evidence matches MembershipRefresh::Stale { draining: true })
    &&& (result is Stale <==> evidence matches MembershipRefresh::Stale { draining: false })
    &&& (result is Fail <==> evidence is Failed)
    &&& (result matches MembershipRefreshAction::Fail(error) ==>
        (evidence matches MembershipRefresh::Failed(observed) && observed == error))
}

}
