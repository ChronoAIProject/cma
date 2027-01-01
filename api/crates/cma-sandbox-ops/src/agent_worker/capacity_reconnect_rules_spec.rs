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
    reply: CapacityReconnectReply, result: ReconnectAction,
) -> bool {
    (result == ReconnectAction::Recovered <==> reply == CapacityReconnectReply::RecordedCompleted)
        && (result == ReconnectAction::Deferred <==> reply != CapacityReconnectReply::RecordedCompleted)
}


pub open spec fn capacity_reconnect_visit_rule(
    reply: ReconnectAction, revision: u64, visit: CapacityReconnectVisit,
) -> bool {
    &&& (visit is Attach <==> reply == ReconnectAction::Ordinary { expected_revision: revision })
    &&& (visit is Scheduled <==> reply is Recovered)
    &&& (visit is Deferred <==> !(reply is Recovered)
        && reply != ReconnectAction::Ordinary { expected_revision: revision })
}

}
