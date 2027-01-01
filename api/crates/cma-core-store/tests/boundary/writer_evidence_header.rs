use cma_core_store::agent_log_segments::{
    evidence::{
        header::{seek_fields_allowed, SeekField},
        read_evidence, EvidenceRecord,
    },
    Head, MIGRATION, READER,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson};

#[test]
fn evidence_seek_fields_require_both_exact_int64s() {
    use SeekField::{Absent, Int64, Other};

    assert!(seek_fields_allowed("output_change", Int64, Int64));
    assert!(!seek_fields_allowed("output_change", Int64, Other));
    assert!(!seek_fields_allowed("output_change", Absent, Int64));
    assert!(seek_fields_allowed("operation", Absent, Absent));
    assert!(!seek_fields_allowed("operation", Absent, Other));
    assert!(!seek_fields_allowed("operation", Int64, Int64));
}

#[test]
fn evidence_reader_matches_the_exact_stored_header() {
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
    let row = doc! {
        "_id": format!("12:agt_evidence:{incarnation}:2:g1:operation:1:3"),
        "format_version": 1_i64,
        "agent_id": "agt_evidence",
        "incarnation": incarnation,
        "evidence_generation": "g1",
        "kind": "operation",
        "entity_key": "3",
        "through_seq": 20_i64,
        "head_revision": 4_i64,
        "record": {
            "type": "operation",
            "operation_sequence": 3_i64,
            "sequence": 12_i64,
        },
    };
    assert!(matches!(
        read_evidence(&head, "operation", "3", row.clone()),
        Ok(EvidenceRecord::Operation {
            operation_sequence: 3,
            sequence: 12
        }),
    ));
    for (field, value) in [
        ("_id", Bson::String("foreign".into())),
        ("evidence_generation", Bson::String("g2".into())),
        ("head_revision", Bson::Int64(0)),
        ("through_seq", Bson::Int64(21)),
        ("change_ordinal", Bson::Null),
    ] {
        let mut changed = row.clone();
        changed.insert(field, value);
        assert!(matches!(
            read_evidence(&head, "operation", "3", changed),
            Err(SandboxStoreError::Corrupt(_)),
        ));
    }
}
