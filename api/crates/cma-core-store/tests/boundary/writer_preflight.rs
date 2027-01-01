use cma_core_store::agent_log_segments::{
    writer_plan::{
        plan,
        preflight::{preflight, PreflightRefusal, PublicationBinding},
        AppendCapacity, EncodedBatch, RolloverPermission, SourceFormat,
    },
    Head, MIGRATION, READER,
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{spec::BinarySubtype, Binary};

#[test]
fn custody_precedes_key_and_binary_envelope() {
    let head = PublicationBinding {
        agent: "agt_writer",
        incarnation: "retained",
        last_seq: 14,
    };
    let foreign = PublicationBinding {
        agent: "agt_other",
        ..head
    };
    let displaced = PublicationBinding {
        incarnation: "previous",
        ..head
    };
    let stale = PublicationBinding {
        last_seq: 13,
        ..head
    };
    assert_eq!(
        preflight(head, foreign, 0, false, 31, 2),
        Err(PreflightRefusal::SequenceConflict)
    );
    assert_eq!(
        preflight(head, displaced, 512, true, 64, 2),
        Err(PreflightRefusal::SequenceConflict)
    );
    assert_eq!(
        preflight(head, stale, 512, true, 64, 2),
        Err(PreflightRefusal::SequenceConflict)
    );
    assert_eq!(preflight(head, head, 1, true, 64, 2), Ok(()));
    assert_eq!(preflight(head, head, 512, true, 64, 2), Ok(()));
    for (key_bytes, generic, leaf_bytes, count) in [
        (0, true, 64, 2),
        (513, true, 64, 2),
        (512, false, 64, 2),
        (512, true, 63, 2),
        (512, true, 0, i64::MAX),
    ] {
        assert_eq!(
            preflight(head, head, key_bytes, generic, leaf_bytes, count),
            Err(PreflightRefusal::Corrupt)
        );
    }
}

#[test]
fn planner_refuses_stale_custody_before_the_seal_envelope() {
    let head = Head {
        agent_id: "agt_writer".into(),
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
    let entry = AgentLogEntry {
        agent_id: AgentId(head.agent_id.clone()),
        seq: 2,
        appended_at: "2026-11-05T00:00:00Z".into(),
        kind: AgentLogKind::AgentMessage {
            content: "fixture".into(),
        },
    };
    let batch = EncodedBatch::for_turn(&head, &[entry], None).unwrap();
    let displaced = Head {
        incarnation: "1".repeat(64),
        ..head.clone()
    };
    head.validate().unwrap();
    displaced.validate().unwrap();
    let leaves = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![0; 32],
    };
    let long_key = "é".repeat(257);
    assert!(matches!(
        plan(
            &displaced,
            leaves.clone(),
            &batch,
            AppendCapacity::Normal,
            RolloverPermission::Normal,
            SourceFormat::Segmented,
            &long_key
        ),
        Err(SandboxStoreError::SequenceConflict)
    ));
    assert!(matches!(
        plan(
            &head,
            leaves.clone(),
            &batch,
            AppendCapacity::Normal,
            RolloverPermission::Normal,
            SourceFormat::Segmented,
            &long_key
        ),
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(plan(
        &head,
        leaves,
        &batch,
        AppendCapacity::Normal,
        RolloverPermission::Normal,
        SourceFormat::Segmented,
        &"é".repeat(256)
    )
    .is_ok());
}
