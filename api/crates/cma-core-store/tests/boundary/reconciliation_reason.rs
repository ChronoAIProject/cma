use cma_core_store::agent_commands::reconciliation_reason::Reason;

#[test]
fn reconciliation_reasons_keep_their_persisted_disposition() {
    use Reason::*;

    for (reason, code, parked, target_lost) in [
        (MalformedEnvelope, "malformed_envelope", false, false),
        (InvalidLane, "invalid_lane", true, false),
        (InvalidFold, "invalid_fold", true, false),
        (LaneRead, "lane_read", false, false),
        (MissingAgent, "missing_agent", false, false),
        (MissingLane, "missing_lane", false, false),
        (UnsupportedAgent, "unsupported_agent", false, false),
        (UnsupportedLane, "unsupported_lane", false, false),
        (AgentRead, "agent_read", false, false),
        (EvidenceRead, "evidence_read", false, false),
        (EvidenceCapacity, "evidence_capacity", false, false),
        (MissingEvidence, "missing_evidence", false, false),
        (InvalidEvidence, "invalid_evidence", true, false),
        (
            StopResponseRuntimeReplaced,
            "stop_response_runtime_replaced",
            true,
            true,
        ),
        (
            StopResponseTurnChanged,
            "stop_response_turn_changed",
            true,
            true,
        ),
        (
            StopResponseSourceSettled,
            "stop_response_source_settled",
            true,
            true,
        ),
        (ContinuationRead, "continuation_read", false, false),
        (ContinuationFold, "continuation_fold", false, false),
    ] {
        assert_eq!(reason.code(), code);
        assert_eq!(reason.parked(), parked, "{code}");
        assert_eq!(reason.stop_response_target_loss(), target_lost, "{code}");
    }
}
