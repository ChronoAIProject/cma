use cma_core_store::agent_log_segments::{
    evidence::{plan, read_evidence, EvidenceRecord},
    Head, MIGRATION, READER,
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEvidenceChange};

fn head() -> Head {
    Head {
        agent_id: "agt_evidence".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: 20,
        active_count: 20,
        active_bytes: 2048,
        previous_seal: None,
        lifetime_count: 20,
        lifetime_bytes: 2048,
        projection_format: 1,
        evidence_generation: "g1".into(),
        projection_through: 20,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    }
}

#[test]
fn evidence_writer_keeps_the_original_kind_and_key() {
    let head = head();
    let row = plan(
        &head,
        AgentLogEvidenceChange::Approval {
            approval_id: "a:β".into(),
            request_sequence: Some(2),
            turn_sequence: None,
            epoch: 1,
        },
    )
    .unwrap();
    assert_eq!(row.get_str("kind").unwrap(), "approval");
    assert_eq!(row.get_str("entity_key").unwrap(), "a:β");
    assert_eq!(
        row.get_str("_id").unwrap(),
        format!("12:agt_evidence:{}:2:g1:approval:4:a:β", "0".repeat(64)),
    );
    assert!(matches!(
        read_evidence(&head, "approval", "a:β", row),
        Ok(EvidenceRecord::Approval { approval_id, .. }) if approval_id == "a:β"
    ));
}

#[test]
fn evidence_reader_requires_both_exact_strings() {
    let head = head();
    let mut row = plan(
        &head,
        AgentLogEvidenceChange::Operation {
            operation_sequence: 12,
            sequence: 20,
        },
    )
    .unwrap();
    assert_eq!(row.get_str("kind").unwrap(), "operation");
    assert_eq!(row.get_str("entity_key").unwrap(), "12");
    assert_eq!(
        row.get_str("_id").unwrap(),
        format!("12:agt_evidence:{}:2:g1:operation:2:12", "0".repeat(64)),
    );
    assert!(matches!(
        read_evidence(&head, "operation", "12", row.clone()),
        Ok(EvidenceRecord::Operation {
            operation_sequence: 12,
            sequence: 20,
        }),
    ));

    row.insert(
        "_id",
        format!("12:agt_evidence:{}:2:g1:operation:3:012", "0".repeat(64)),
    );
    row.insert("entity_key", "012");
    assert!(matches!(
        read_evidence(&head, "operation", "012", row),
        Err(SandboxStoreError::Corrupt(_)),
    ));
}
