use cma_core_store::agent_log_segments::{
    writer_plan::{plan, AppendCapacity, EncodedBatch, RolloverPermission, SourceFormat},
    Head, MIGRATION, READER,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{spec::BinarySubtype, Binary};

#[test]
fn publisher_links_the_returned_seal_and_keeps_append_custody() {
    let previous = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![3; 32],
    };
    let current = Head {
        agent_id: "agt_join".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 4,
        active_ordinal: 1,
        active_start_seq: 2,
        last_seq: 10_001,
        active_count: 10_000,
        active_bytes: 1_000_000,
        previous_seal: Some(previous.clone()),
        lifetime_count: 10_001,
        lifetime_bytes: 1_000_100,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: 10_001,
        migration_id: MIGRATION.into(),
        required_reader: READER.into(),
    };
    let [first, second] = [10_002, 10_003].map(|seq| AgentLogEntry {
        agent_id: AgentId("agt_join".into()),
        seq,
        appended_at: "2026-11-05T00:00:00Z".into(),
        kind: AgentLogKind::AgentMessage {
            content: "fixture".into(),
        },
    });

    let batch = EncodedBatch::for_turn(&current, &[first], None).unwrap();
    let rollover = plan(
        &current,
        Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![7; 320_000],
        },
        &batch,
        AppendCapacity::Normal,
        RolloverPermission::Normal,
        SourceFormat::Segmented,
        "writer-link-roll",
    )
    .unwrap();
    let sealed = rollover.seal.unwrap();
    assert_eq!(sealed.previous_seal, Some(previous.clone()));
    assert_ne!(sealed.seal_digest, previous);
    assert_eq!(
        rollover.head.previous_seal,
        Some(sealed.seal_digest.clone())
    );
    assert_eq!(
        (
            rollover.head.active_ordinal,
            rollover.head.active_start_seq,
            rollover.head.active_count,
            rollover.head.last_seq,
            rollover.head.lifetime_count,
            rollover.head.projection_through,
        ),
        (2, 10_002, 1, 10_002, 10_002, 10_002),
    );

    let batch = EncodedBatch::for_turn(&rollover.head, &[second], None).unwrap();
    let append = plan(
        &rollover.head,
        Binary {
            subtype: BinarySubtype::Generic,
            bytes: vec![8; 32],
        },
        &batch,
        AppendCapacity::Normal,
        RolloverPermission::Normal,
        SourceFormat::Segmented,
        "writer-link-append",
    )
    .unwrap();
    assert!(append.seal.is_none());
    assert_eq!(append.head.previous_seal, Some(sealed.seal_digest));
    assert_eq!(
        (
            append.head.active_ordinal,
            append.head.active_start_seq,
            append.head.active_count,
            append.head.last_seq,
            append.head.lifetime_count,
            append.head.projection_through,
        ),
        (2, 10_002, 2, 10_003, 10_003, 10_003),
    );
}
