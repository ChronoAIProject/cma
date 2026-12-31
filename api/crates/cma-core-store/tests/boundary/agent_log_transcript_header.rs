use cma_core_store::agent_log_segments::transcript_materialize::TranscriptHeaderRequest;
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::SandboxStoreError, AgentLogEntry, AgentLogKind, AgentTranscriptRole,
        AgentTurnOutcome, TypedFailure,
    },
};

fn row(seq: u64, kind: AgentLogKind) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId("agt_fixture".into()),
        seq,
        appended_at: format!("2026-09-05T00:00:{seq:02}Z"),
        kind,
    }
}

fn rows() -> Vec<AgentLogEntry> {
    vec![
        row(5, AgentLogKind::TurnCompleted { turn_sequence: 4 }),
        row(
            2,
            AgentLogKind::OwnerMessage {
                content: "original owner input".into(),
            },
        ),
        row(
            4,
            AgentLogKind::TurnStarted {
                turn_sequence: 4,
                model: None,
                origin_key: None,
            },
        ),
        row(
            7,
            AgentLogKind::TurnMetadataSet {
                turn_sequence: 4,
                metadata: [("key".into(), "value".into())].into(),
            },
        ),
    ]
}

#[test]
fn header_validates_unseen_facts_before_projecting_the_watermark() {
    let facts = super::agent_log_transcript_points::facts();
    let mut rows = rows();
    let early = TranscriptHeaderRequest::new(&facts, 7)
        .unwrap()
        .materialize(&rows, 4)
        .unwrap();
    assert_eq!(early.outcome, AgentTurnOutcome::Active);
    assert!(early.metadata.is_empty());
    assert_eq!(early.owner_message, "original owner input");
    assert_eq!(early.messages[0].role, AgentTranscriptRole::Owner);
    assert_eq!(early.messages[0].sequence, 2);
    let complete = TranscriptHeaderRequest::new(&facts, 7)
        .unwrap()
        .materialize(&rows, 7)
        .unwrap();
    assert_eq!(
        complete.outcome,
        AgentTurnOutcome::Completed {
            at: "2026-09-05T00:00:05Z".into()
        }
    );
    assert_eq!(
        complete.metadata.get("key").map(String::as_str),
        Some("value")
    );

    rows[3].kind = AgentLogKind::TurnMetadataSet {
        turn_sequence: 6,
        metadata: Default::default(),
    };
    assert!(matches!(
        TranscriptHeaderRequest::new(&facts, 7)
            .unwrap()
            .materialize(&rows, 4),
        Err(SandboxStoreError::Corrupt(_))
    ));
    rows[3].kind = AgentLogKind::TurnMetadataSet {
        turn_sequence: 4,
        metadata: Default::default(),
    };
    rows.insert(
        0,
        row(
            4,
            AgentLogKind::TurnStarted {
                turn_sequence: 4,
                model: Some("wrong".into()),
                origin_key: None,
            },
        ),
    );
    assert!(matches!(
        TranscriptHeaderRequest::new(&facts, 7)
            .unwrap()
            .materialize(&rows, 7),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn completed_source_requires_recorded_loss_to_project_failure() {
    let mut facts = super::agent_log_transcript_points::facts();
    facts.end_sequence = Some(8);
    facts.first_gap_sequence = Some(5);
    facts.lost_frames = 1;
    facts.outcome = AgentTurnOutcome::Failed {
        at: "2026-09-05T00:00:08Z".into(),
        failure: TypedFailure {
            class: "provider".into(),
            detail: "lost".into(),
        },
    };
    let mut rows = rows();
    rows[0] = row(8, AgentLogKind::TurnCompleted { turn_sequence: 4 });
    let turn = TranscriptHeaderRequest::new(&facts, 8)
        .unwrap()
        .materialize(&rows, 8)
        .unwrap();
    assert_eq!(turn.outcome, facts.outcome);
    facts.lost_frames = 0;
    facts.first_gap_sequence = None;
    assert!(matches!(
        TranscriptHeaderRequest::new(&facts, 8)
            .unwrap()
            .materialize(&rows, 4),
        Err(SandboxStoreError::Corrupt(_))
    ));
}
