use cma_sandbox_domain::first_message::{FirstMessageDelivery, FirstMessageRecord};
use cma_sandbox_domain::SandboxModelError;

#[test]
fn first_message_keeps_legacy_storage_and_dispatch_refusal_order() {
    let at = "2026-01-02T03:04:05Z";
    let mut message = FirstMessageRecord::new("creation-1", "hello", at).unwrap();
    let wire = serde_json::to_string(&message).unwrap();
    assert_eq!(
        wire,
        concat!(
            r#"{"origin_key":"creation-1","text":"hello","payload_sha256":"#,
            r#""2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824","purpose":"task","#,
            r#""state":"queued","attempt":0,"recovery_generation":0,"fence_sequence":0,"dispatch_generation":0,"#,
            r#""queued_at":"2026-01-02T03:04:05Z"}"#,
        )
    );
    assert_eq!(
        serde_json::from_str::<FirstMessageRecord>(&wire).unwrap(),
        message
    );

    let mut legacy: serde_json::Value = serde_json::from_str(&wire).unwrap();
    legacy.as_object_mut().unwrap().remove("purpose");
    let decoded = serde_json::from_value::<FirstMessageRecord>(legacy.clone()).unwrap();
    assert_eq!(decoded.purpose, None);
    assert_eq!(serde_json::to_value(&decoded).unwrap(), legacy);
    legacy["purpose"] = serde_json::json!("Task");
    let error = serde_json::from_value::<FirstMessageRecord>(legacy).unwrap_err();
    assert_eq!(error.to_string(), "unknown variant `Task`, expected `setup` or `task`");

    assert_eq!(
        message.fence_dispatch(0, 1, at.into()),
        Err(SandboxModelError::invalid_value(
            "agent.conversation.first_message.dispatch_fence",
        ))
    );
    assert_eq!(message.state, FirstMessageDelivery::Queued);
    assert_eq!(message.attempt, 0);

    assert_eq!(
        message.fence_dispatch_for(2, 3, 4, "invalid".into()),
        Err(SandboxModelError::invalid_value(
            "agent.conversation.first_message",
        ))
    );
    assert_eq!(message.state, FirstMessageDelivery::DispatchFenced);
    assert_eq!(message.attempt, 1);
    assert_eq!(message.fence_sequence, 3);
    assert_eq!(message.dispatch_generation, 4);
    assert_eq!(message.turn_sequence, Some(2));
}

#[test]
fn retained_trigger_binding_keeps_its_wire_fields_and_onboarding_key() {
    use cma_sandbox_domain::trigger_first_message_binding::TriggerFirstMessageBinding;
    use serde_json::json;

    let mut wire = json!({
        "schema_version": 1,
        "launch_id": "launch-original",
        "legacy_trigger_id": "trigger-original",
        "creation_key": "create-original",
        "creation_fingerprint": "fingerprint",
        "agent_created_at": "2026-01-02T03:04:05Z",
        "sandbox_created_at": "2026-01-02T03:04:00Z",
        "profile_digest": "profile",
        "workspace_id": "workspace-original",
        "worktree_id": "worktree-original",
        "sandbox_id": "sandbox-original",
        "origin_key": "create-original",
        "payload_sha256": "payload",
        "queued_at": "2026-01-02T03:04:05Z",
        "receipt": {
            "envelope": {
                "schema_version": 1,
                "command_id": "command-original",
                "agent_id": "agent-original",
                "owner": {"kind": "person", "subject": "owner"},
                "actor": {"kind": "trigger", "subject": "owner", "launch_id": "launch-original"},
                "source": {"kind": "trigger", "reference": "launch-original"},
                "correlation_id": "key",
                "request_fingerprint": "request",
                "authorization": {"authority_id": "trigger-first:launch-original", "policy_revision": 1, "grant_revision": null},
                "command": {
                    "type": "message",
                    "input": {"content": [{"type": "text", "text": "hello"}]},
                    "order": {"type": "append"},
                    "metadata": {}
                }
            },
            "response_id": null,
            "admitted_at": "2026-01-02T03:04:05Z",
            "agent_order": 1,
            "event_cursor": 1
        },
        "key_sha256": "key",
        "queue_deadline": "2026-01-02T03:09:05Z"
    });
    let binding: TriggerFirstMessageBinding = serde_json::from_value(wire.clone()).unwrap();
    assert!(!binding.is_onboarding_setup());
    assert_eq!(binding.document_key(), "launch-original");
    assert_eq!(binding.agent_id().as_str(), "agent-original");
    assert_eq!(binding.sandbox_id().as_str(), "sandbox-original");
    assert_eq!(serde_json::to_value(&binding).unwrap(), wire);

    wire.as_object_mut().unwrap().remove("launch_id");
    wire.as_object_mut().unwrap().remove("legacy_trigger_id");
    wire["onboarding"] = json!({"operation_id": "onboarding", "purpose": "setup", "desktop": true});
    let binding: TriggerFirstMessageBinding = serde_json::from_value(wire.clone()).unwrap();
    assert!(binding.is_onboarding_setup());
    assert_eq!(binding.document_key(), "onboarding:agent-original");
    assert_eq!(serde_json::to_value(&binding).unwrap(), wire);
    for (field, value, is_setup) in [
        ("operation_id", json!("other"), true),
        ("purpose", json!("task"), false),
        ("desktop", json!(false), true),
    ] {
        let mut changed = wire.clone();
        changed["onboarding"][field] = value;
        let changed: TriggerFirstMessageBinding = serde_json::from_value(changed).unwrap();
        assert_ne!(binding, changed, "{field}");
        assert_eq!(changed.is_onboarding_setup(), is_setup, "{field}");
    }
    let mut invalid_purpose = wire.clone();
    invalid_purpose["onboarding"]["purpose"] = json!("Setup");
    let error = serde_json::from_value::<TriggerFirstMessageBinding>(invalid_purpose)
        .err()
        .expect("the purpose uses its existing lowercase spelling");
    assert_eq!(error.to_string(), "unknown variant `Setup`, expected `setup` or `task`");
    wire["unknown"] = json!(true);
    assert!(serde_json::from_value::<TriggerFirstMessageBinding>(wire).is_err());
}

#[test]
fn first_message_startup_validates_before_replay_or_mutation() {
    let at = "2026-01-02T03:04:05Z";
    let later = "2026-01-02T03:04:06Z";
    let mut message = FirstMessageRecord::new("creation-1", "hello", at).unwrap();
    message.fail_startup(later.into()).unwrap();
    assert_eq!(message.state, FirstMessageDelivery::Failed);
    assert_eq!(message.failed_at.as_deref(), Some(later));
    let failure = message.failure.as_ref().unwrap();
    assert_eq!(failure.code, "agent_startup_failed");
    assert!(!failure.retryable);
    let failed = message.clone();
    message.fail_startup(at.into()).unwrap();
    assert_eq!(message, failed);

    message.text.clear();
    let invalid = message.clone();
    assert_eq!(
        message.fail_startup(at.into()),
        Err(SandboxModelError::invalid_value("agent.conversation.first_message"))
    );
    assert_eq!(message, invalid);

    let mut attempted = FirstMessageRecord::new("creation-1", "hello", at).unwrap();
    attempted.fence_dispatch_for(2, 3, 4, at.into()).unwrap();
    let original = attempted.clone();
    assert_eq!(
        attempted.fail_startup(later.into()),
        Err(SandboxModelError::invalid_value("first_message.startup_failure"))
    );
    assert_eq!(attempted, original);
}
