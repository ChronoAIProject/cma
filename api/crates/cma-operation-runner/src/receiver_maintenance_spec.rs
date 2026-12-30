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

pub open spec fn inactive_retirement_result<Stop, Operation>(facts: ReceiverRetirementFacts<Stop, Operation>, result: bool) -> bool {
    result == ((facts.status is Stopped || facts.status is Failed || facts.status is Deleted)
        && facts.active_turn is None && facts.stop_request is None && facts.operation is None
        && facts.cleanup_count == 0)
}

pub open spec fn inactive_retirement_observation_result<Stop, Operation>(
    observed: Result<Option<ReceiverRetirementFacts<Stop, Operation>>, ()>,
    result: Option<bool>,
) -> bool {
    &&& (result is None <==> observed is Err)
    &&& (observed matches Ok(None) ==> result == Some(true))
    &&& (observed matches Ok(Some(facts)) ==>
        (result matches Some(retired) && inactive_retirement_result(facts, retired)))
}

pub open spec fn cooperative_handoff_blocked_result(
    active_work_count: usize, active_turn: Option<u64>, result: bool,
) -> bool {
    !result <==> active_work_count == 0 && active_turn is None
}

pub open spec fn maintenance_failure_needs_expiry_result(
    error: &OwnershipError, result: bool,
) -> bool {
    result <==> *error is Unavailable
}

pub open spec fn maintenance_failure_after_expiry_result(
    error: &OwnershipError, expired: bool, result: &OwnershipError,
) -> bool {
    if expired && *error is Unavailable {
        *result == OwnershipError::Stale
    } else {
        result == error
    }
}

pub open spec fn renewal_failure_checks_expiry_result(
    phase: &str, error: &OwnershipError, result: bool,
) -> bool {
    result <==> *error is Stale && (phase@ == "ownership_maintenance"@ || phase@ == "membership_view"@)
}

pub open spec fn unconfirmed_retirement_check_result(
    check: UnconfirmedRetirementCheck, observed: bool, allowed: bool,
) -> bool {
    allowed <==> observed == (check is Retiring)
}

pub open spec fn receiver_handoff_action_result<Failure>(
    observed: &Result<bool, Failure>, cancelled: bool, result: &ReceiverHandoffAction<Failure>,
) -> bool {
    &&& (*result is ReturnStatus <==> *observed is Ok)
    &&& (*result is RecheckCancelled <==> *observed is Err && cancelled)
    &&& (*result is ReturnError <==> *observed is Err && !cancelled)
    &&& (*result matches ReceiverHandoffAction::ReturnStatus(complete) ==> *observed == Ok(complete))
    &&& (*result matches ReceiverHandoffAction::RecheckCancelled(error) ==> *observed == Err(error))
    &&& (*result matches ReceiverHandoffAction::ReturnError(error) ==> *observed == Err(error))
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
