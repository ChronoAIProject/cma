use cma_core_store::agent_log_segments::{
    reads::{validate_source_row, validate_turn_witness},
    Head, TransactionLogError, MIGRATION, READER,
};
use layer2_core::{
    ids::{AgentId, WorkspaceId, WorktreeId},
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};

fn original_source_head() -> Head {
    Head {
        agent_id: "agt_fixture".into(),
        format_version: 1,
        incarnation: "a".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 1,
        active_count: 1,
        active_bytes: 12,
        previous_seal: None,
        lifetime_count: 1,
        lifetime_bytes: 12,
        projection_format: 1,
        evidence_generation: "generation".into(),
        projection_through: 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

#[test]
fn source_identity_refuses_a_wrong_agent_before_a_missing_creation_tag() {
    let head = original_source_head();
    let original = AgentLogEntry {
        agent_id: AgentId("agt_fixture".into()),
        seq: 1,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: WorkspaceId("wks_fixture".into()),
            worktree_id: WorktreeId("wkt_fixture".into()),
        },
    };
    validate_source_row(&head, &original, 1, 1).unwrap();
    let mut invalid = AgentLogEntry {
        kind: AgentLogKind::Deleted,
        ..original
    };
    assert!(matches!(
        validate_source_row(&head, &invalid, 1, 1),
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    invalid.agent_id = AgentId("agt_other".into());
    assert!(matches!(
        validate_source_row(&head, &invalid, 1, 1),
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
    invalid.agent_id = AgentId("agt_fixture".into());
    invalid.seq = 9_223_372_036_854_775_808;
    assert!(matches!(
        validate_source_row(&head, &invalid, i64::MIN, i64::MAX),
        Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict
        ))
    ));
}

#[test]
fn retained_turn_matches_the_agent_row_and_embedded_start() {
    let original = AgentLogEntry {
        agent_id: AgentId("agt_fixture".into()),
        seq: 7,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind: AgentLogKind::TurnStarted {
            turn_sequence: 7,
            model: None,
            origin_key: None,
        },
    };
    assert!(validate_turn_witness("agt_fixture", 7, Some(&original)));
    assert!(!validate_turn_witness("agt_other", 7, Some(&original)));
    assert!(!validate_turn_witness("agt_fixture", 8, Some(&original)));
    assert!(!validate_turn_witness("agt_fixture", 7, None));
    let wrong = AgentLogEntry {
        kind: AgentLogKind::TurnStarted {
            turn_sequence: 8,
            model: None,
            origin_key: None,
        },
        ..original
    };
    assert!(!validate_turn_witness("agt_fixture", 7, Some(&wrong)));
}

#[test]
fn a_source_row_names_only_the_creation_and_the_start_of_a_turn() {
    use cma_core_store::agent_log_segments::reads::{source::SourceEvent, source_event};
    super::agent_log_events::assert_names(
        |kind| match source_event(kind) {
            SourceEvent::Created => "created".into(),
            SourceEvent::TurnStarted(turn) => format!("started {turn}"),
            SourceEvent::Other => "other".into(),
        },
        &[("Created", "created"), ("TurnStarted", "started 11")],
        "other",
    );
}
