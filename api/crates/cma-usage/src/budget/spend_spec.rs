verus! {

pub open spec fn operator_open_rule(operator: &OperatorAdmissionState, result: bool) -> bool {
    result <==> operator is Open
}

pub open spec fn operator_stop_rule(stop: Option<OperatorStop>, result: OperatorAdmissionState) -> bool {
    &&& (result is Open <==> stop.is_none())
    &&& (result matches OperatorAdmissionState::Stopped(record) ==> stop == Some(record))
    &&& !(result is Unreadable)
}

pub open spec fn has_closure(closures: Seq<Closure>, reason: ClosureReason, end: int) -> bool {
    exists|index: int| 0 <= index < end && (#[trigger] closures[index]).reason == reason
}

pub open spec fn commitment_refusal_rule(
    state: &PlatformAdmissionState, cause: AdmissionCause, result: Option<AdmissionRefusal>,
) -> bool {
    let stopped = has_closure(state.closures@, ClosureReason::SpendStop, state.closures@.len() as int);
    let unavailable = has_closure(state.closures@, ClosureReason::MeteringUnavailable, state.closures@.len() as int);
    let paused = cause == AdmissionCause::Fresh && !(state.operator_control is Open);
    &&& (result == Some(AdmissionRefusal::Budget(BudgetError::PlatformExhausted)) <==> stopped)
    &&& (result == Some(AdmissionRefusal::Budget(BudgetError::Unavailable)) <==> !stopped && unavailable)
    &&& (result == Some(AdmissionRefusal::Paused) <==> !stopped && !unavailable && paused)
    &&& (result.is_none() <==> !stopped && !unavailable && !paused)
}

pub open spec fn fresh_commitment_refusal_rule(
    state: &PlatformAdmissionState, result: Option<AdmissionRefusal>,
) -> bool {
    commitment_refusal_rule(state, AdmissionCause::Fresh, result)
}

pub open spec fn commitment_closed_rule(state: &PlatformAdmissionState, result: bool) -> bool {
    result <==> !(state.operator_control is Open)
        || super::period::blocks_commitments(state.closures@)
}

pub open spec fn registration_closed_rule(state: &PlatformAdmissionState, result: bool) -> bool {
    !result <==> state.operator_control is Open && state.closures@.len() == 0
}


impl vstd::std_specs::convert::FromSpecImpl<Option<OperatorStop>> for OperatorAdmissionState {
    open spec fn obeys_from_spec() -> bool { true }

    closed spec fn from_spec(stop: Option<OperatorStop>) -> Self {
        match stop {
            Some(record) => Self::Stopped(record),
            None => Self::Open,
        }
    }
}

}
