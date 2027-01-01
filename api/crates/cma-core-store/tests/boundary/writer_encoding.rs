use cma_core_store::agent_log_segments::{
    writer_plan::{
        encoding::{encoded_total, row_matches},
        EncodedBatch,
    },
    Head, MIGRATION, READER,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};

#[test]
fn identity_binds_the_agent_position_and_created_tag() {
    let writer = "agt_encoding_fixture";
    assert!(row_matches(writer, writer, 0, 0, 1, true));
    assert!(row_matches(writer, writer, 8, 2, 11, false));
    assert!(!row_matches(
        writer,
        "agt_encoding_fixturf",
        8,
        2,
        11,
        false
    ));
    assert!(!row_matches(writer, writer, 8, 2, 10, false));
    assert!(!row_matches(writer, writer, 0, 0, 1, false));
    assert!(!row_matches(writer, writer, 1, 0, 2, true));
    assert!(row_matches(
        writer,
        writer,
        9_007_199_254_740_990,
        0,
        9_007_199_254_740_991,
        false
    ));
    assert!(!row_matches(
        writer,
        writer,
        9_007_199_254_740_991,
        0,
        9_007_199_254_740_992,
        false
    ));
    assert!(row_matches(writer, writer, 1, 63, 65, false));
    assert!(!row_matches(writer, writer, 1, 64, 66, false));
}

#[test]
fn bson_accounting_keeps_exact_document_and_segment_limits() {
    assert_eq!(encoded_total(0, 16_777_216), Some(16_777_216));
    assert_eq!(encoded_total(0, 16_777_217), None);
    assert_eq!(encoded_total(69_206_015, 1), Some(69_206_016));
    assert_eq!(encoded_total(69_206_016, 1), None);
    assert_eq!(encoded_total(i64::MAX, 1), None);
}

#[test]
fn foreign_row_is_refused_before_its_oversized_bson() {
    let head = Head {
        agent_id: "agt_encoding_fixture".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 1,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 1,
        active_count: 1,
        active_bytes: 100,
        previous_seal: None,
        lifetime_count: 1,
        lifetime_bytes: 100,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 1,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let mut entry = AgentLogEntry {
        agent_id: AgentId("agt_other".into()),
        seq: 2,
        appended_at: "2026-11-05T00:00:00Z".into(),
        kind: AgentLogKind::AgentMessage {
            content: "x".repeat(16_777_216),
        },
    };
    assert!(matches!(
        EncodedBatch::for_turn(&head, std::slice::from_ref(&entry), None),
        Err(SandboxStoreError::SequenceConflict)
    ));
    entry.agent_id = AgentId(head.agent_id.clone());
    assert!(matches!(
        EncodedBatch::for_turn(&head, &[entry], None),
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    ));
}
