use cma_core_store::conversation_checkpoint_storage::{
    read, rules::*, Publication, FIELD, LEASE_FIELD,
};
use layer2_core::sandbox::{
    store::{AgentMessageCheckpoint, SandboxStoreError},
    AgentUpdateOutcome,
};
use mongodb::bson::{doc, Bson};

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
        .install(&source, &mut live)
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
        .install(&source, &mut settlement)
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
        .install(&source, &mut fields)
        .is_err());
    assert_eq!(
        fields.keys().map(String::as_str).collect::<Vec<_>>(),
        [LEASE_FIELD]
    );
}

#[test]
fn stream_carry_requires_matching_validated_generation() {
    assert!(may_reopen(8, 8, true));
    assert!(!may_reopen(7, 8, true));
    assert!(!may_reopen(8, 8, false));
}
