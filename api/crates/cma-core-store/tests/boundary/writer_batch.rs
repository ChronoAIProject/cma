use cma_core_store::agent_log_segments::{
    writer_plan::{
        batch::stamp, plan, preflight::PublicationBinding, AppendCapacity, EncodedBatch,
        RolloverPermission, SourceFormat,
    },
    Head, MIGRATION, READER,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{spec::BinarySubtype, Binary};

#[test]
fn batch_stamp_uses_the_observed_rows_bytes_and_head() {
    let head = PublicationBinding {
        agent: "agt_one",
        incarnation: "retained",
        last_seq: 71,
    };
    let full = stamp(head, 64, 16_384).unwrap();
    assert_eq!((full.row_count, full.encoded_bytes), (64, 16_384));
    assert_eq!(
        (
            full.binding.agent,
            full.binding.incarnation,
            full.binding.last_seq
        ),
        ("agt_one", "retained", 71)
    );
    let empty = stamp(head, 0, 0).unwrap();
    assert_eq!((empty.row_count, empty.encoded_bytes), (0, 0));
    assert!(stamp(head, 65, 16_385).is_none());
}

#[test]
fn a_failed_later_row_cannot_return_a_partial_batch() {
    let head = Head {
        agent_id: "agt_one".into(),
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
    let mut entries = [2, 4].map(|seq| AgentLogEntry {
        agent_id: AgentId(head.agent_id.clone()),
        seq,
        appended_at: "2026-11-05T00:00:00Z".into(),
        kind: AgentLogKind::AgentMessage {
            content: "fixture".into(),
        },
    });
    assert!(matches!(
        EncodedBatch::for_turn(&head, &entries, None),
        Err(SandboxStoreError::SequenceConflict)
    ));

    entries[1].seq = 3;
    let batch = EncodedBatch::for_turn(&head, &entries, None).unwrap();
    let rows = batch.rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get_i64("seq").unwrap(), 2);
    assert_eq!(rows[1].get_i64("seq").unwrap(), 3);
    let bytes = (rows[0].as_bytes().len() + rows[1].as_bytes().len()) as i64;
    let next = plan(
        &head,
        Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![0; 32],
        },
        &batch,
        AppendCapacity::Normal,
        RolloverPermission::Normal,
        SourceFormat::Segmented,
        "writer-batch",
    )
    .unwrap();
    assert_eq!(next.head.last_seq, 3);
    assert_eq!(next.head.active_bytes, 100 + bytes);
    assert!(next.seal.is_none());
}
