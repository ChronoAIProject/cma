verus! {
    pub open spec fn reconciliation_target_loss_result(reason: Reason, result: bool) -> bool {
        !result <==> (reason != Reason::StopResponseRuntimeReplaced
            && reason != Reason::StopResponseTurnChanged
            && reason != Reason::StopResponseSourceSettled)
    }

    pub open spec fn reconciliation_parked_result(reason: Reason, result: bool) -> bool {
        !result <==> (reason == Reason::MalformedEnvelope
            || reason == Reason::LaneRead
            || reason == Reason::MissingAgent
            || reason == Reason::MissingLane
            || reason == Reason::UnsupportedAgent
            || reason == Reason::UnsupportedLane
            || reason == Reason::AgentRead
            || reason == Reason::EvidenceRead
            || reason == Reason::EvidenceCapacity
            || reason == Reason::MissingEvidence
            || reason == Reason::ContinuationRead
            || reason == Reason::ContinuationFold)
    }
}
