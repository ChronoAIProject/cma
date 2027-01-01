use cma_core_store::conversation_receipt_replay::{
    logs_match, receipt_agent_filter, rules::receipt_includes as includes,
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind};
use layer2_core::AgentId;

fn row(seq: u64, mode: &str) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId("agt_replay_fixture".into()),
        seq,
        appended_at: "2026-09-01T00:00:00Z".into(),
        kind: AgentLogKind::ModeChanged { mode: mode.into() },
    }
}

#[test]
fn replay_compares_the_original_count_and_tail() {
    let expected = [row(7, "first"), row(8, "second")];
    assert!(logs_match(&expected, &expected, 8).unwrap());
    assert!(!logs_match(&expected, &expected, 9).unwrap());
    assert!(!logs_match(&expected[..1], &expected, 8).unwrap());
    assert!(!logs_match(&[], &[], 0).unwrap());
}

#[test]
fn replay_preserves_the_first_sequence_or_payload_difference() {
    let expected = [row(7, "first"), row(8, "second")];
    let wrong_sequence = row(6, "altered");
    let wrong_content = row(7, "altered");
    assert!(!logs_match(&[wrong_sequence, row(8, "changed")], &expected, 8).unwrap());
    assert!(matches!(
        logs_match(&[wrong_content, row(9, "second")], &expected, 8),
        Err(SandboxStoreError::SequenceConflict)
    ));
}

#[test]
fn replay_scan_includes_the_original_first_sequence() {
    assert!(!includes(6, 7));
    assert!(includes(7, 7));
    assert!(includes(8, 7));
    assert!(includes(u64::MAX, u64::MAX));
}

#[test]
fn receipt_query_keeps_the_exact_agent_key() {
    let id = AgentId("agt_requested".into());
    assert_eq!(
        receipt_agent_filter(&id),
        mongodb::bson::doc! { "_id": "agt_requested" }
    );
    let different = AgentId("agt_other".into());
    assert_eq!(
        receipt_agent_filter(&different),
        mongodb::bson::doc! { "_id": "agt_other" }
    );
}
