use cma_core_store::agent_log_segments::transcript_materialize::{
    rules::{earlier_point, header_points, next_point},
    TranscriptHeaderRequest,
};
use layer2_core::sandbox::{
    store::SandboxStoreError, AgentLogTurnFacts, AgentTranscriptRole, AgentTurnOutcome,
};

pub(super) fn facts() -> AgentLogTurnFacts {
    AgentLogTurnFacts {
        turn_sequence: 4,
        previous_turn: None,
        started_at: "2026-09-05T00:00:04Z".into(),
        origin_key: None,
        model: None,
        legacy_model_known: false,
        response_usage: None,
        response_usage_sequence: None,
        prewrite_failure_sequence: None,
        approval_change_sequence: None,
        conversation_id: "conversation".into(),
        runtime_generation: 1,
        usage: None,
        usage_sequence: None,
        owner_sequence: Some(2),
        first_assistant_sequence: None,
        last_message: Some((2, AgentTranscriptRole::Owner, true)),
        metadata_sequence: Some(7),
        lost_frames: 0,
        first_gap_sequence: None,
        end_sequence: Some(5),
        source_completed: true,
        title_eligible: false,
        outcome: AgentTurnOutcome::Completed {
            at: "2026-09-05T00:00:05Z".into(),
        },
    }
}

#[test]
fn header_points_are_ordered_distinct_and_exact() {
    assert_eq!(header_points(4, 2, Some(7), Some(5)), [2, 4, 5, 7]);
    assert_eq!(header_points(4, 4, Some(7), Some(7)), [4, 7]);
    assert_eq!(header_points(4, 2, None, None), [2, 4]);
    assert_eq!(earlier_point(Some(4), Some(2), Some(2)), Some(4));
    assert_eq!(next_point(4, 2, Some(5), Some(7), 7), None);

    let mut facts = facts();
    assert_eq!(
        TranscriptHeaderRequest::new(&facts, 7)
            .unwrap()
            .source_points(),
        [2, 4, 5, 7]
    );
    assert!(matches!(
        TranscriptHeaderRequest::new(&facts, 6),
        Err(SandboxStoreError::Corrupt(_))
    ));
    facts.metadata_sequence = facts.end_sequence;
    assert_eq!(
        TranscriptHeaderRequest::new(&facts, 7)
            .unwrap()
            .source_points(),
        [2, 4, 5]
    );
    facts.owner_sequence = None;
    assert!(matches!(
        TranscriptHeaderRequest::new(&facts, 7),
        Err(SandboxStoreError::Corrupt(_))
    ));
}
