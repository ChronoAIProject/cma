use layer2_core::sandbox::{store::SandboxStoreError, AgentLogCheckpoint};
use serde_json::json;

#[test]
fn checkpoint_receipt_preserves_the_version_one_wire_shape() {
    let empty = json!({
        "format": 1,
        "valid": true,
        "through_seq": 0,
        "latest_started_turn_sequence": null,
        "active_turn_sequence": null,
        "latest_message_sequence": null,
        "latest_message_role": null,
        "latest_message_nonempty": false,
        "active_owner_message": false,
        "active_agent_message_count": 0,
        "active_gap_frames": 0,
        "latest_outcome": null,
        "answer_turn_sequence": null,
        "answer_sequence": null,
        "conversation_id": null,
        "runtime_generation": null,
        "queued_owner_messages": [],
        "steering_expected_sequence": null,
        "turn_metadata_set": false,
        "steering_fence_appended_at": null,
        "creation_seen": false
    });
    assert_eq!(
        serde_json::to_value(AgentLogCheckpoint::empty()).unwrap(),
        empty
    );

    for field in empty.as_object().unwrap().keys() {
        let mut old = empty.clone();
        old.as_object_mut().unwrap().remove(field);
        let decoded = serde_json::from_value::<AgentLogCheckpoint>(old);
        if empty[field].is_null() || field == "creation_seen" {
            let decoded = decoded.unwrap();
            decoded.validate().unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), empty);
        } else {
            assert!(decoded.is_err(), "missing field {field}");
        }
    }

    let mut old = empty.clone();
    old["unused_future_field"] = json!({"value": 17});
    let decoded = serde_json::from_value::<AgentLogCheckpoint>(old).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), empty);

    let mut wrong_format = empty;
    wrong_format["format"] = json!(2);
    wrong_format["valid"] = json!(false);
    assert!(matches!(
        serde_json::from_value::<AgentLogCheckpoint>(wrong_format)
            .unwrap()
            .validate(),
        Err(SandboxStoreError::Corrupt(detail)) if detail == "unsupported semantic checkpoint format"
    ));
}

#[test]
fn checkpoint_receipt_preserves_populated_fields_when_marked_untrusted() {
    let saved = json!({
        "format": 1,
        "valid": false,
        "through_seq": 19,
        "latest_started_turn_sequence": 11,
        "active_turn_sequence": 11,
        "latest_message_sequence": 15,
        "latest_message_role": "agent",
        "latest_message_nonempty": true,
        "active_owner_message": true,
        "active_agent_message_count": 2,
        "active_gap_frames": 3,
        "latest_outcome": "active",
        "answer_turn_sequence": 4,
        "answer_sequence": 7,
        "conversation_id": "fixture conversation",
        "runtime_generation": 8,
        "queued_owner_messages": [{
            "sequence": 9,
            "content_sha256": "synthetic-hash",
            "nonempty": true
        }],
        "steering_expected_sequence": 20,
        "turn_metadata_set": true,
        "steering_fence_appended_at": "2026-09-05T00:00:01Z",
        "creation_seen": true
    });
    let decoded: AgentLogCheckpoint = serde_json::from_value(saved.clone()).unwrap();
    decoded.validate().unwrap();
    assert!(!decoded.valid);
    assert_eq!(decoded.through_seq, 19);
    assert_eq!(decoded.latest_turn(), Some(11));
    assert_eq!(decoded.active_turn_sequence, Some(11));
    assert_eq!(
        decoded
            .answer_context()
            .map(|answer| (answer.turn_sequence, answer.answer_sequence)),
        Some((4, 7))
    );
    assert_eq!(serde_json::to_value(decoded).unwrap(), saved);

    for (field, default) in [
        ("creation_seen", json!(false)),
        ("steering_fence_appended_at", json!(null)),
    ] {
        let mut old = saved.clone();
        old.as_object_mut().unwrap().remove(field);
        let decoded: AgentLogCheckpoint = serde_json::from_value(old.clone()).unwrap();
        decoded.validate().unwrap();
        old[field] = default;
        assert_eq!(serde_json::to_value(decoded).unwrap(), old);
    }

    for (field, spelling) in [
        ("latest_message_role", "owner"),
        ("latest_outcome", "completed"),
        ("latest_outcome", "failed"),
        ("latest_outcome", "interrupted"),
    ] {
        let mut retained = saved.clone();
        retained[field] = json!(spelling);
        let decoded: AgentLogCheckpoint = serde_json::from_value(retained.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), retained);
    }
    for (field, spelling) in [
        ("latest_message_role", "Agent"),
        ("latest_message_role", "agent "),
        ("latest_outcome", "Active"),
        ("latest_outcome", " active"),
    ] {
        let mut retained = saved.clone();
        retained[field] = json!(spelling);
        assert!(serde_json::from_value::<AgentLogCheckpoint>(retained).is_err());
    }

    let mut claimed_valid = saved;
    claimed_valid["valid"] = json!(true);
    assert!(matches!(
        serde_json::from_value::<AgentLogCheckpoint>(claimed_valid)
            .unwrap()
            .validate(),
        Err(SandboxStoreError::Corrupt(detail)) if detail == "semantic checkpoint state is internally inconsistent"
    ));
}

#[test]
fn checkpoint_receipt_checks_the_answer_and_head_before_trusting_old_state() {
    let mut saved = serde_json::to_value(AgentLogCheckpoint::empty()).unwrap();
    saved["creation_seen"] = json!(true);
    saved["through_seq"] = json!(19);
    saved["latest_started_turn_sequence"] = json!(11);
    saved["latest_outcome"] = json!("completed");
    saved["answer_turn_sequence"] = json!(11);
    saved["answer_sequence"] = json!(19);
    let checkpoint: AgentLogCheckpoint = serde_json::from_value(saved.clone()).unwrap();
    checkpoint.validate().unwrap();
    assert_eq!(checkpoint.answer_sequence, Some(19));

    for (field, value) in [
        ("creation_seen", json!(false)),
        ("through_seq", json!(18)),
        ("answer_sequence", json!(20)),
        ("answer_sequence", json!(11)),
        ("answer_sequence", json!(0)),
    ] {
        let mut invalid = saved.clone();
        invalid[field] = value;
        let checkpoint: AgentLogCheckpoint = serde_json::from_value(invalid.clone()).unwrap();
        assert!(matches!(
            checkpoint.validate(),
            Err(SandboxStoreError::Corrupt(detail)) if detail == "semantic checkpoint state is internally inconsistent"
        ));

        invalid["valid"] = json!(false);
        let untrusted: AgentLogCheckpoint = serde_json::from_value(invalid.clone()).unwrap();
        untrusted.validate().unwrap();
        assert_eq!(serde_json::to_value(untrusted).unwrap(), invalid);
    }
}

#[test]
fn checkpoint_receipt_enforces_the_signed_answer_limit_when_trusted() {
    let last_signed = 9_223_372_036_854_775_807_u64;
    let first_unsigned_only = 9_223_372_036_854_775_808_u64;
    let mut saved = serde_json::to_value(AgentLogCheckpoint::empty()).unwrap();
    saved["creation_seen"] = json!(true);
    // Both answers are within the receipt's head, so only the signed limit
    // distinguishes the two trusted cases.
    saved["through_seq"] = json!(first_unsigned_only);
    saved["latest_started_turn_sequence"] = json!(11);
    saved["latest_outcome"] = json!("completed");
    saved["answer_turn_sequence"] = json!(11);

    for (sequence, trusted, rejected) in [
        (last_signed, true, false),
        (first_unsigned_only, true, true),
        (first_unsigned_only, false, false),
    ] {
        saved["answer_sequence"] = json!(sequence);
        saved["valid"] = json!(trusted);
        let checkpoint: AgentLogCheckpoint = serde_json::from_value(saved.clone()).unwrap();
        if rejected {
            assert!(matches!(
                checkpoint.validate(),
                Err(SandboxStoreError::Corrupt(detail)) if detail == "semantic checkpoint state is internally inconsistent"
            ));
        } else {
            checkpoint.validate().unwrap();
        }
        assert_eq!(serde_json::to_value(checkpoint).unwrap(), saved);
    }
}
