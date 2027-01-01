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

    pub open spec fn reconciliation_code_result(reason: Reason, code: &str) -> bool {
        match reason {
            Reason::MalformedEnvelope => code@ == "malformed_envelope"@,
            Reason::InvalidLane => code@ == "invalid_lane"@,
            Reason::InvalidFold => code@ == "invalid_fold"@,
            Reason::LaneRead => code@ == "lane_read"@,
            Reason::MissingAgent => code@ == "missing_agent"@,
            Reason::MissingLane => code@ == "missing_lane"@,
            Reason::UnsupportedAgent => code@ == "unsupported_agent"@,
            Reason::UnsupportedLane => code@ == "unsupported_lane"@,
            Reason::AgentRead => code@ == "agent_read"@,
            Reason::EvidenceRead => code@ == "evidence_read"@,
            Reason::EvidenceCapacity => code@ == "evidence_capacity"@,
            Reason::MissingEvidence => code@ == "missing_evidence"@,
            Reason::InvalidEvidence => code@ == "invalid_evidence"@,
            Reason::StopResponseRuntimeReplaced => code@ == "stop_response_runtime_replaced"@,
            Reason::StopResponseTurnChanged => code@ == "stop_response_turn_changed"@,
            Reason::StopResponseSourceSettled => code@ == "stop_response_source_settled"@,
            Reason::ContinuationRead => code@ == "continuation_read"@,
            Reason::ContinuationFold => code@ == "continuation_fold"@,
        }
    }
}
