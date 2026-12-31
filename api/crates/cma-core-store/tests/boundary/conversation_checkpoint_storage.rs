use cma_core_store::conversation_checkpoint_storage::{
    carry_checkpoint_with, read, rules::*, Publication, FIELD, LEASE_FIELD,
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
fn missing_checkpoint_differs_from_explicit_null() {
    assert!(read(&Document::new()).unwrap().is_none());
    for malformed in [Bson::Null, Bson::Int64(0)] {
        assert!(matches!(
            read(&doc! { (FIELD): malformed }),
            Err(SandboxStoreError::Corrupt(message)) if message == "invalid agent message checkpoint"
        ));
    }
    assert_eq!(checkpoint_decode::<u64, u8>(Some(Ok(17))), Ok(Some(17)));
}

#[test]
fn encoding_sets_only_the_checkpoint_or_preserves_the_error() {
    let payload = doc! { "private": [1, 2] };
    assert_eq!(
        checkpoint_encoded_field::<_, u8>(Ok(payload.clone())),
        Ok((FIELD, payload))
    );
    assert_eq!(checkpoint_encoded_field::<Document, _>(Err(9)), Err(9));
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

#[test]
fn metadata_write_fences_attached_or_exact_detached_clear() {
    let attached = checkpoint_metadata_plan(62, Some(8), &["$unset"]);
    assert_eq!(attached.sequence, 62);
    assert_eq!(attached.sequence_field, "record.conversation.last_seq");
    assert_eq!(attached.history_seal_field, "channel_history_seal");
    assert!(!attached.history_seal_exists);
    assert_eq!(attached.target, CheckpointWriteTarget::Attached(8));

    let detached = checkpoint_metadata_plan(62, None, &["$set", "$unset"]);
    assert_eq!(
        detached.target,
        CheckpointWriteTarget::DetachedClear {
            null_generation_field: "record.conversation.runtime_generation",
        }
    );
    for operators in [&[][..], &["$inc"][..], &["$UNSET"][..]] {
        assert_eq!(
            checkpoint_metadata_plan(62, None, operators).target,
            CheckpointWriteTarget::Conflict
        );
    }
}

#[test]
fn metadata_write_requires_an_applied_guard_or_one_match() {
    assert!(checkpoint_write_accepted(
        CheckpointWriteObservation::Guarded(true)
    ));
    assert!(!checkpoint_write_accepted(
        CheckpointWriteObservation::Guarded(false)
    ));
    assert!(checkpoint_write_accepted(
        CheckpointWriteObservation::Detached(1)
    ));
    assert!(!checkpoint_write_accepted(
        CheckpointWriteObservation::Detached(0)
    ));
    assert!(!checkpoint_write_accepted(
        CheckpointWriteObservation::Detached(2)
    ));
}

#[tokio::test]
async fn checkpoint_carry_writes_the_exact_successor_or_clears() {
    use std::{cell::RefCell, future::ready};

    let calls = RefCell::new(Vec::new());
    carry_checkpoint_with(
        None::<u64>,
        |_| panic!("absent checkpoint must not be advanced"),
        |_| ready(Err("absent checkpoint must not be written")),
    )
    .await
    .unwrap();

    for successor in [Some(17), None] {
        calls.borrow_mut().clear();
        let result = carry_checkpoint_with(
            Some(12),
            |stored| {
                calls.borrow_mut().push(("advance", Some(stored)));
                successor
            },
            |checkpoint| {
                calls.borrow_mut().push(("write", checkpoint));
                ready(Err("original guarded write refusal"))
            },
        )
        .await;
        assert_eq!(
            *calls.borrow(),
            [("advance", Some(12)), ("write", successor)]
        );
        assert_eq!(result, Err("original guarded write refusal"));
    }
}

#[test]
fn metadata_update_installs_original_or_clears_both_fields() {
    let checkpoint = String::from("existing checkpoint");
    let original = checkpoint.as_str();
    assert_eq!(
        checkpoint_update(Some(original)),
        CheckpointUpdate::Install {
            operator: "$set",
            checkpoint: original,
        }
    );
    assert_eq!(
        checkpoint_update::<&str>(None),
        CheckpointUpdate::Clear {
            operator: "$unset",
            fields: ["agent_message_checkpoint", "agent_message_checkpoint_lease"],
            value: "",
        }
    );
}

#[test]
fn checkpoint_agent_lookup_uses_only_the_requested_agent_id() {
    let query = checkpoint_agent_lookup("agt-exact");
    assert_eq!(query.field, "_id");
    assert_eq!(query.id, "agt-exact");
    assert_eq!(
        cma_core_store::conversation_checkpoint_storage::checkpoint_agent_filter("agt-exact"),
        doc! {"_id": "agt-exact"}
    );
}

#[test]
fn missing_checkpoint_read_is_optional_but_the_guarded_write_needs_a_row() {
    assert!(matches!(
        checkpoint_lookup::<u64>(CheckpointLookupMode::ReadSnapshot, None),
        CheckpointLookup::Absent
    ));
    assert!(matches!(
        checkpoint_lookup::<u64>(CheckpointLookupMode::WriteGuarded, None),
        CheckpointLookup::MissingWriteTarget
    ));
    for mode in [
        CheckpointLookupMode::ReadSnapshot,
        CheckpointLookupMode::WriteGuarded,
    ] {
        assert!(matches!(
            checkpoint_lookup(mode, Some(17)),
            CheckpointLookup::UseRow(17)
        ));
    }
}

#[test]
fn snapshot_decodes_one_row_in_agent_first_order() {
    use std::cell::RefCell;

    let row = doc! { "_id": "agt-original", "checkpoint": 17_i64 };
    let calls = RefCell::new(Vec::new());
    let paired = checkpoint_snapshot_pair(
        &row,
        |observed| {
            assert!(std::ptr::eq(observed, &row));
            calls.borrow_mut().push("Agent");
            observed.get_str("_id")
        },
        |observed| {
            assert!(std::ptr::eq(observed, &row));
            calls.borrow_mut().push("checkpoint");
            observed.get_i64("checkpoint").map(Some)
        },
    );
    assert_eq!(paired.unwrap(), ("agt-original", Some(17)));
    assert_eq!(*calls.borrow(), ["Agent", "checkpoint"]);

    let refused = checkpoint_snapshot_pair(
        &row,
        |_| Err::<(), _>("original Agent refusal"),
        |_| -> Result<Option<()>, &str> {
            panic!("Agent refusal must stop the checkpoint decoder")
        },
    );
    assert_eq!(refused, Err("original Agent refusal"));
    let malformed = checkpoint_snapshot_pair(
        &row,
        |_| Ok("decoded Agent"),
        |_| Err::<Option<()>, _>("original checkpoint refusal"),
    );
    assert_eq!(malformed, Err("original checkpoint refusal"));
}

#[test]
fn checkpoint_only_read_preserves_the_snapshot_outcome() {
    assert_eq!(
        checkpoint_snapshot_projection::<u64, _>(Err("snapshot failed")),
        Err("snapshot failed")
    );
    assert_eq!(
        checkpoint_snapshot_projection::<u64, ()>(Ok(None)),
        Ok(None)
    );
    assert_eq!(
        checkpoint_snapshot_projection::<u64, ()>(Ok(Some(None))),
        Ok(None)
    );
    assert_eq!(
        checkpoint_snapshot_projection::<u64, ()>(Ok(Some(Some(17)))),
        Ok(Some(17))
    );
}

#[test]
fn reopened_output_keeps_only_the_advanced_stream() {
    let checkpoint = CheckpointAnchor {
        conversation: "reopen",
        generation: 8,
        turn: Some(5),
        sequence: 12,
    };
    let current = SuccessorAnchor {
        conversation: Some("reopen"),
        generation: Some(8),
        turn: Some(5),
        sequence: 12,
    };
    let stream = String::from("retained stream");
    assert_eq!(
        reopened_output(checkpoint, current, 8, Some(&stream)),
        Some(&stream)
    );
    assert_eq!(reopened_output(checkpoint, current, 7, Some(&stream)), None);
    assert_eq!(
        reopened_output::<&String>(checkpoint, current, 8, None),
        None
    );
    assert_eq!(
        reopened_output(
            checkpoint,
            SuccessorAnchor {
                sequence: 11,
                ..current
            },
            8,
            Some(&stream),
        ),
        None
    );
}

#[test]
fn retained_checkpoint_validates_only_a_present_value() {
    let absent = validate_read_checkpoint(None::<u64>, |_| -> Result<(), ()> {
        panic!("validator called without a checkpoint")
    });
    assert_eq!(absent, Ok(None));
    let present = validate_read_checkpoint(Some(17_u64), |value| {
        assert_eq!(*value, 17);
        Ok::<(), &str>(())
    });
    assert_eq!(present, Ok(Some(17)));
    let invalid = validate_read_checkpoint(Some(17_u64), |_| Err("invalid checkpoint"));
    assert_eq!(invalid, Err("invalid checkpoint"));
}

#[test]
fn checkpoint_write_validates_before_encoding_the_same_value() {
    use std::cell::RefCell;

    let checkpoint = String::from("original checkpoint");
    let refused = encode_valid_checkpoint(
        &checkpoint,
        |_| Err("invalid checkpoint"),
        |_| -> Result<(), &str> { panic!("encoder called after validation refusal") },
    );
    assert_eq!(refused, Err("invalid checkpoint"));
    let calls = RefCell::new(Vec::new());
    let encoded = encode_valid_checkpoint(
        &checkpoint,
        |value| {
            assert!(std::ptr::eq(value, &checkpoint));
            calls.borrow_mut().push("validate");
            Ok::<(), &str>(())
        },
        |value| {
            assert!(std::ptr::eq(value, &checkpoint));
            calls.borrow_mut().push("encode");
            Ok(value.as_bytes())
        },
    );
    assert_eq!(encoded, Ok((FIELD, checkpoint.as_bytes())));
    assert_eq!(*calls.borrow(), ["validate", "encode"]);
    let failed =
        encode_valid_checkpoint(&checkpoint, |_| Ok(()), |_| Err::<(), _>("encoding failed"));
    assert_eq!(failed, Err("encoding failed"));
}
