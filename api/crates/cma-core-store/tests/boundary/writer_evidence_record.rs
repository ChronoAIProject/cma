use cma_core_store::agent_log_segments::{
    evidence::{read_evidence, EvidenceRecord},
    Head, MIGRATION, READER,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::doc;

#[test]
fn legacy_evidence_refs_keep_their_exact_order() {
    let incarnation = "0".repeat(64);
    let head = Head {
        agent_id: "agt_evidence".into(),
        format_version: 1,
        incarnation: incarnation.clone(),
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
    };
    let operation = doc! {
        "_id": format!("12:agt_evidence:{incarnation}:2:g1:operation:1:3"),
        "format_version": 1_i64,
        "agent_id": "agt_evidence",
        "incarnation": incarnation.as_str(),
        "evidence_generation": "g1",
        "kind": "operation",
        "entity_key": "3",
        "through_seq": 20_i64,
        "head_revision": 4_i64,
        "record": { "type": "operation", "operation_sequence": 3_i64, "sequence": 3_i64 },
    };
    assert!(matches!(
        read_evidence(&head, "operation", "3", operation.clone()),
        Ok(EvidenceRecord::Operation {
            operation_sequence: 3,
            sequence: 3,
        }),
    ));

    let mut queued = operation;
    queued.insert(
        "_id",
        format!("12:agt_evidence:{incarnation}:2:g1:queued:1:3"),
    );
    queued.insert("kind", "queued");
    queued.insert(
        "record",
        doc! { "type": "queued", "sequence": 3_i64, "consumed_by": 3_i64 },
    );
    assert!(matches!(
        read_evidence(&head, "queued", "3", queued.clone()),
        Err(SandboxStoreError::Corrupt(_)),
    ));

    queued.insert(
        "record",
        doc! { "type": "queued", "sequence": 3_i64, "consumed_by": 4_i64 },
    );
    assert!(matches!(
        read_evidence(&head, "queued", "3", queued),
        Ok(EvidenceRecord::Queued {
            sequence: 3,
            consumed_by: Some(4),
        }),
    ));
}

#[test]
fn a_record_needs_its_own_check_and_exact_seek_fields() {
    use cma_core_store::agent_log_segments::evidence::acceptance::{record_accepted, RecordCheck};

    let retained = |valid, stored| {
        record_accepted(RecordCheck::Retained {
            valid,
            stored,
            expected: ("turn", "7"),
        })
    };
    assert!(retained(true, ("turn", "7")));
    assert!(!retained(false, ("turn", "7")));
    assert!(!retained(true, ("queued", "7")));
    assert!(!retained(true, ("turn", "8")));
    assert!(record_accepted(RecordCheck::Output));
    assert!(!record_accepted(RecordCheck::UncheckedOutput));
}
