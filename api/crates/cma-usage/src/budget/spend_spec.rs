verus! {

pub open spec fn operator_open_rule(operator: &OperatorAdmissionState, result: bool) -> bool {
    result <==> operator is Open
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

}
