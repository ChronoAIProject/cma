verus! {

pub open spec fn capacity_reconnect_plan_rule<Request>(
    evidence: CapacityReconnectEvidence<Request>,
    result: CapacityReconnectPlan<Request>,
) -> bool {
    match result {
        CapacityReconnectPlan::Return(ReconnectAction::Ordinary { expected_revision }) =>
            evidence == (CapacityReconnectEvidence::Ordinary { expected_revision }),
        CapacityReconnectPlan::Return(ReconnectAction::Deferred) =>
            evidence == CapacityReconnectEvidence::Deferred,
        CapacityReconnectPlan::Return(ReconnectAction::Recovered) => false,
        CapacityReconnectPlan::ConfirmAccepted(request) => evidence == CapacityReconnectEvidence::Completed(request),
    }
}

pub open spec fn capacity_reconnect_completion_rule(
    recorded_completed: Option<bool>, result: ReconnectAction,
) -> bool {
    (result == ReconnectAction::Recovered <==> recorded_completed == Some(true))
        && (result == ReconnectAction::Deferred <==> recorded_completed != Some(true))
}

}
