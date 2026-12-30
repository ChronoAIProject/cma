use cma_core_store::conversation_checkpoint_storage::{
    read, rules::*, Publication, FIELD, LEASE_FIELD,
};
use layer2_core::sandbox::{
    store::{AgentMessageCheckpoint, SandboxStoreError},
    AgentUpdateOutcome,
};
use mongodb::bson::{doc, Bson, Document};

fn fixture_lease(row: &Document, id: &str) -> Document {
    doc! {"update_id": id, "lease": row.get_document("op_lease").unwrap().clone()}
}

#[test]
fn live_publication_installs_the_lease_before_the_checkpoint() {
    assert_eq!(
        fields(PublicationKind::Live),
        (Some(FieldWrite::Lease), FieldWrite::Checkpoint)
    );
    assert_eq!(
        fields(PublicationKind::Settlement),
        (None, FieldWrite::Checkpoint)
    );
    assert!(read(&doc! {}).unwrap().is_none());
    assert!(
        matches!(read(&doc! {FIELD: Bson::Null}), Err(SandboxStoreError::Corrupt(text)) if text == "invalid agent message checkpoint")
    );

    let checkpoint = AgentMessageCheckpoint {
        version: 1,
        update_id: "93111111-1111-4111-8111-111111111112".into(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: "fixture-conversation".into(),
        runtime_generation: 8,
        active_turn: None,
        after_seq: 7,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: None,
    };
    let source = doc! {"op_lease": {"op_fence": 3_i64}};
    let mut live = doc! {};
    Publication::Live(&checkpoint)
        .install(&source, &mut live, fixture_lease)
        .unwrap();
    assert_eq!(
        live.keys().map(String::as_str).collect::<Vec<_>>(),
        ["agent_message_checkpoint_lease", "agent_message_checkpoint"]
    );
    assert_eq!(
        live.get_document(LEASE_FIELD).unwrap(),
        &doc! {"update_id": "93111111-1111-4111-8111-111111111112", "lease": {"op_fence": 3_i64}}
    );
    assert_eq!(read(&live).unwrap().as_ref(), Some(&checkpoint));

    let mut settlement = doc! {};
    Publication::Settlement(&checkpoint)
        .install(&source, &mut settlement, fixture_lease)
        .unwrap();
    assert_eq!(
        settlement.keys().map(String::as_str).collect::<Vec<_>>(),
        [FIELD]
    );
    assert_eq!(settlement.get(FIELD), live.get(FIELD));

    let invalid = AgentMessageCheckpoint {
        version: 0,
        ..checkpoint
    };
    let mut fields = doc! {};
    assert!(Publication::Live(&invalid)
        .install(&source, &mut fields, fixture_lease)
        .is_err());
    assert_eq!(
        fields.keys().map(String::as_str).collect::<Vec<_>>(),
        [LEASE_FIELD]
    );
}

#[test]
fn stream_carry_requires_matching_validated_generation() {
    let checkpoint = CheckpointAnchor {
        conversation: "conversation",
        generation: 8,
        turn: Some(5),
        sequence: 12,
    };
    let current = SuccessorAnchor {
        conversation: Some("conversation"),
        generation: Some(8),
        turn: Some(5),
        sequence: 12,
    };
    assert!(may_reopen(checkpoint, current, 8));
    assert!(!may_reopen(checkpoint, current, 7));
    for misaligned in [
        SuccessorAnchor {
            conversation: None,
            ..current
        },
        SuccessorAnchor {
            conversation: Some("other"),
            ..current
        },
        SuccessorAnchor {
            generation: Some(7),
            ..current
        },
        SuccessorAnchor {
            turn: None,
            ..current
        },
        SuccessorAnchor {
            sequence: 11,
            ..current
        },
    ] {
        assert!(!may_reopen(checkpoint, misaligned, 8));
    }
}
