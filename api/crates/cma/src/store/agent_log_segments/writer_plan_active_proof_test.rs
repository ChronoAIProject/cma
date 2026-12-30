use super::*;

fn head(count: i64, bytes: i64) -> Head {
    Head {
        agent_id: "agt_rollover_fixture".into(),
        format_version: 1,
        incarnation: "0".repeat(64),
        revision: 4,
        active_ordinal: 0,
        active_start_seq: 1,
        last_seq: count,
        active_count: count,
        active_bytes: bytes,
        previous_seal: None,
        lifetime_count: count,
        lifetime_bytes: bytes,
        projection_format: 1,
        evidence_generation: "initial".into(),
        projection_through: count,
        migration_id: super::super::MIGRATION.into(),
        required_reader: super::super::READER.into(),
    }
}

fn entry(seq: u64, content: String) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId("agt_rollover_fixture".into()),
        seq,
        appended_at: "2026-11-05T00:00:00Z".into(),
        kind: AgentLogKind::AgentMessage { content },
    }
}

fn publication(
    head: &Head,
    batch: &EncodedBatch,
    class: AppendCapacity,
    permission: RolloverPermission,
    source: SourceFormat,
) -> Result<PublicationPlan, SandboxStoreError> {
    plan(
        head,
        digest::binary(vec![7; head.active_count as usize * 32]),
        batch,
        class,
        permission,
        source,
        "fixture-publication",
    )
}

#[test]
fn active_proof_rollover_keeps_only_the_new_source_bytes() {
    let current = head(10_000, 1_000_000);
    let batch = EncodedBatch::for_turn(
        &current,
        &[
            entry(10_001, "new one".into()),
            entry(10_002, "new two".into()),
        ],
        None,
    )
    .unwrap();
    let result = publication(
        &current,
        &batch,
        AppendCapacity::Normal,
        RolloverPermission::Normal,
        SourceFormat::Segmented,
    )
    .unwrap();
    let prior = digest::binary(vec![7; current.active_count as usize * 32]);
    let proof = super::super::active_proof::ActiveProof::successor(
        &current,
        7,
        8,
        &result,
        &prior,
        batch.rows(),
    )
    .unwrap();
    let document = mongodb::bson::serialize_to_document(&proof).unwrap();
    let leaves = document.get_binary_generic("leaves").unwrap();
    assert_eq!(leaves.len(), 64);
    for (offset, row) in batch.rows().iter().enumerate() {
        let expected = digest::leaf(
            &current.agent_id,
            &current.incarnation,
            current.last_seq + offset as i64 + 1,
            row.as_bytes(),
        );
        assert_eq!(&leaves[offset * 32..(offset + 1) * 32], &expected.bytes);
    }
    assert_eq!(document.get_i64("agent_revision").unwrap(), 8);
    assert_eq!(
        document
            .get_document("head")
            .unwrap()
            .get_i64("active_start_seq")
            .unwrap(),
        10_001
    );
}
