use cma_core_store::lifecycle_transaction::integrity_write::{
    classify_aggregate_write, classify_log_write, materialize_logs,
};
use cma_core_store::lifecycle_transaction::publication_rules::{
    publication_write_failure, PublicationRow, PublicationWriteFailure,
};
use cma_core_store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::AgentLogKind;
use layer2_core::AgentId;

#[test]
fn a_duplicate_key_is_a_refusal_for_its_row() {
    use PublicationWriteFailure::{Driver, Duplicate, SequenceConflict};

    for (duplicate, row, expected) in [
        (true, PublicationRow::Aggregate, Duplicate),
        (true, PublicationRow::Log, SequenceConflict),
        (false, PublicationRow::Aggregate, Driver),
        (false, PublicationRow::Log, Driver),
    ] {
        assert_eq!(publication_write_failure(duplicate, row), expected);
    }
}

#[test]
fn another_driver_error_is_kept_for_both_rows() {
    for classify in [classify_aggregate_write, classify_log_write] {
        let error = classify(mongodb::error::Error::custom("connection closed"));
        assert!(
            matches!(error, ApplyError::Driver(error) if error.to_string().contains("connection closed"))
        );
    }
}

#[test]
fn new_logs_continue_directly_after_the_captured_head() {
    let agent = AgentId("agent-1".into());
    let kinds = [
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        AgentLogKind::TurnInterrupted { turn_sequence: 4 },
    ];
    let logs = materialize_logs(&agent, 40, &kinds, "2026-01-01T00:00:00Z").unwrap();
    assert_eq!(logs.iter().map(|log| log.seq).collect::<Vec<_>>(), [41, 42]);
    assert!(logs.iter().zip(&kinds).all(|(log, kind)| log.kind == *kind
        && log.agent_id == agent
        && log.appended_at == "2026-01-01T00:00:00Z"));

    let last = materialize_logs(&agent, u64::MAX - 1, &kinds[..1], "t").unwrap();
    assert_eq!(last[0].seq, u64::MAX);
    assert!(matches!(
        materialize_logs(&agent, u64::MAX - 1, &kinds, "t"),
        Err(SandboxStoreError::SequenceConflict)
    ));
    assert!(materialize_logs(&agent, u64::MAX, &[], "t")
        .unwrap()
        .is_empty());
}
