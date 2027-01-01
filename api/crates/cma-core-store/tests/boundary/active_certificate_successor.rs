use cma_core_store::agent_log_segments::{
    active_proof::{
        successor::{successor_leaves, LeafSource},
        ActiveProof,
    },
    digest,
    writer_plan::{plan, AppendCapacity, EncodedBatch, RolloverPermission, SourceFormat},
    Head, MIGRATION, READER,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{spec::BinarySubtype, Binary};
use std::cell::RefCell;

#[test]
fn certificate_successor_uses_original_rows_and_the_exact_seed() {
    let source = LeafSource {
        agent: "agt_one",
        incarnation: "inc_one",
        last: 17,
    };
    let calls = RefCell::new(Vec::new());
    let emit = |agent: &str, incarnation: &str, sequence, row: &u8| {
        assert_eq!((agent, incarnation), ("agt_one", "inc_one"));
        calls.borrow_mut().push((sequence, *row));
        vec![*row, *row + 1]
    };
    assert_eq!(
        successor_leaves(source, &[8, 9], false, &[51, 61], emit),
        Some(vec![8, 9, 51, 52, 61, 62]),
    );
    assert_eq!(calls.take(), [(18, 51), (19, 61)]);
    assert_eq!(
        successor_leaves(source, &[8, 9], true, &[51, 61], emit),
        Some(vec![51, 52, 61, 62]),
    );
    assert_eq!(calls.take(), [(18, 51), (19, 61)]);

    let max_source = LeafSource {
        last: i64::MAX - 1,
        ..source
    };
    assert_eq!(
        successor_leaves(max_source, &[8, 9], false, &[51, 61], emit),
        None,
    );
    assert_eq!(calls.take(), [(i64::MAX, 51)]);
}

#[test]
fn certificate_successor_retains_the_stored_prefix_on_in_place_append() {
    let before = Head {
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
    let batch = EncodedBatch::for_turn(
        &before,
        &[AgentLogEntry {
            agent_id: AgentId(before.agent_id.clone()),
            seq: 2,
            appended_at: "2026-11-05T00:00:00Z".into(),
            kind: AgentLogKind::AgentMessage {
                content: "next row".into(),
            },
        }],
        None,
    )
    .unwrap();
    let prior = digest::binary(vec![8; 32]);
    let after = plan(
        &before,
        prior.clone(),
        &batch,
        AppendCapacity::Normal,
        RolloverPermission::Normal,
        SourceFormat::Segmented,
        "certificate-append",
    )
    .unwrap();
    assert!(after.seal.is_none());
    let wrong_prior = Binary {
        subtype: BinarySubtype::UserDefined(128),
        bytes: prior.bytes.clone(),
    };
    assert!(matches!(
        ActiveProof::successor(&before, 9, 10, &after, &wrong_prior, batch.rows()),
        Err(SandboxStoreError::Corrupt(_)),
    ));
    let certificate = ActiveProof::successor(&before, 9, 10, &after, &prior, batch.rows()).unwrap();
    let leaves = &certificate.leaves().bytes;
    assert_eq!(certificate.agent_revision(), 10);
    assert_eq!(certificate.head(), &after.head);
    assert_eq!(leaves.len(), 64);
    assert_eq!(&leaves[..32], &[8; 32]);
    assert_eq!(
        &leaves[32..],
        digest::leaf(
            &before.agent_id,
            &before.incarnation,
            2,
            batch.rows()[0].as_bytes()
        )
        .bytes,
    );
}
