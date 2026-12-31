use cma_sandbox_domain::binding::model::{same_provider_binding, BindingState, ProviderBinding};
use cma_sandbox_domain::binding::retained_authority::{
    BindingGenerationGuard, ConversationResetFormat,
};
use cma_types::AgentId;

fn binding() -> ProviderBinding {
    serde_json::from_value(serde_json::json!({
        "binding_id": "binding",
        "existing_agent": {"agent_id": "agt_first", "worktree_id": "wkt_first"},
        "manager": "sub_manager",
        "owner": "sub_owner",
        "profile_digest": "profile-digest",
        "sandbox_id": "sbx_first",
        "workspace_id": "wsp_first",
        "state": {"status": "ready"},
        "level": 2,
        "honoured": [],
        "refused": [],
        "profile": {
            "owner": "sub_owner",
            "name": "profile",
            "profile_digest": "profile-digest",
            "agent": {"thinking_effort": "high", "permission_level": "guarded"},
            "honoured": ["skills"],
            "refused": []
        },
        "key_sha256": "key-digest",
        "generation": 3,
        "work": "idle",
        "created_at": "2026-01-01T00:00:00Z",
        "updated_at": "2026-01-01T00:00:00Z",
        "revision": 4
    }))
    .unwrap()
}

#[test]
fn provider_binding_keeps_every_original_identity() {
    let original = binding();
    assert_eq!(original, original.clone());
    let mut changed = original.clone();
    changed.existing_agent.as_mut().unwrap().agent_id = AgentId("agt_other".to_owned());
    assert!(!same_provider_binding(&original, &changed));
    let mut changed = original.clone();
    changed.generation_guard = Some(BindingGenerationGuard {
        generation: 3,
        operation_id: "retained".to_owned(),
    });
    assert_ne!(original, changed);
    let mut changed = original.clone();
    changed.profile.agent.system_prompt = "changed".to_owned();
    assert_ne!(original, changed);
    let mut failed = original.clone();
    failed.state = BindingState::Failed {
        reason: "before".to_owned(),
    };
    let mut other_failure = failed.clone();
    other_failure.state = BindingState::Failed {
        reason: "after".to_owned(),
    };
    assert_ne!(failed, other_failure);
}

#[test]
fn provider_binding_reset_marker_has_the_original_wire_shape() {
    let binding = binding();
    let mut stored = serde_json::to_value(&binding).unwrap();
    assert!(stored.get("reset_format").is_none());
    stored["reset_format"] = serde_json::json!("v1");
    let promoted: ProviderBinding = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(promoted.reset_format, Some(ConversationResetFormat::V1));
    assert_ne!(binding, promoted);
    stored["reset_format"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<ProviderBinding>(stored.clone()).is_err());
    stored["reset_format"] = serde_json::json!("v2");
    assert!(serde_json::from_value::<ProviderBinding>(stored)
        .unwrap_err()
        .to_string()
        .contains("unknown variant `v2`, expected `v1`"));
}
