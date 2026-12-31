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

#[test]
fn retained_binding_authority_requires_current_records_and_matching_scope() {
    use cma_sandbox_domain::binding::{
        authority_rules::retained_binding_authority_matches,
        model::{BindingConversation, BindingConversationState, BindingWork},
    };
    use cma_types::{SandboxId, SubjectId, WorkspaceId};

    let parent = binding();
    let conversation: BindingConversation = serde_json::from_value(serde_json::json!({
        "binding_id": parent.binding_id,
        "generation": parent.generation,
        "conversation_id": "conversation",
        "owner": parent.owner,
        "sandbox_id": parent.sandbox_id,
        "workspace_id": parent.workspace_id,
        "agent_id": "agt_first",
        "worktree_id": "wkt_first",
        "state": "ready",
        "created_at": parent.created_at,
        "updated_at": parent.updated_at,
        "revision": 1,
    }))
    .unwrap();
    let admits = |binding: &ProviderBinding, conversation: &BindingConversation| {
        retained_binding_authority_matches(binding, conversation, binding, conversation)
    };
    assert!(admits(&parent, &conversation));

    let mut provisioning = parent.clone();
    provisioning.state = BindingState::Provisioning;
    provisioning.work = BindingWork::DeliverCredential;
    assert!(admits(&provisioning, &conversation));
    provisioning.work = BindingWork::Idle;
    assert!(!admits(&provisioning, &conversation));
    provisioning.state = BindingState::Retired;
    assert!(!admits(&provisioning, &conversation));

    let mut changed_parent = parent.clone();
    changed_parent.profile.agent.system_prompt = "another prompt".into();
    assert!(!retained_binding_authority_matches(
        &parent,
        &conversation,
        &changed_parent,
        &conversation
    ));
    let mut changed_child = conversation.clone();
    changed_child.revision += 1;
    assert!(!retained_binding_authority_matches(
        &parent,
        &conversation,
        &parent,
        &changed_child
    ));

    let mut wrong = conversation.clone();
    wrong.state = BindingConversationState::Provisioning;
    assert!(!admits(&parent, &wrong));
    wrong = conversation.clone();
    wrong.binding_id = "different".into();
    assert!(!admits(&parent, &wrong));
    wrong = conversation.clone();
    wrong.generation += 1;
    assert!(!admits(&parent, &wrong));
    wrong = conversation.clone();
    wrong.owner = SubjectId("sub_other".into());
    assert!(!admits(&parent, &wrong));
    wrong = conversation.clone();
    wrong.sandbox_id = SandboxId("sbx_other".into());
    assert!(!admits(&parent, &wrong));
    wrong = conversation.clone();
    wrong.workspace_id = WorkspaceId("wsp_other".into());
    assert!(!admits(&parent, &wrong));
}

#[test]
fn provider_binding_validates_tagged_digests_and_original_lifecycle() {
    let mut original = binding();
    original.level = 1;
    original.key_sha256 = "a".repeat(64);
    original.profile_digest = format!("sha256:{}", "b".repeat(64));
    original.profile.profile_digest = original.profile_digest.clone();
    original.honoured.clone_from(&original.profile.honoured);
    assert_eq!(original.validate(), Ok(()));

    for digest in [
        "b".repeat(64),
        format!("sha512:{}", "b".repeat(64)),
        format!("sha256:{}", "B".repeat(64)),
        format!("sha256:{}", "b".repeat(63)),
        format!("sha256:{}", "b".repeat(65)),
        format!("sha256:{}", "é".repeat(32)),
    ] {
        let mut other = original.clone();
        other.profile_digest.clone_from(&digest);
        other.profile.profile_digest = digest.clone();
        assert_eq!(
            other.validate(),
            Err("invalid provider binding record".into())
        );
        let mut other = original.clone();
        other.profile.configuration_digest = Some(digest);
        assert_eq!(
            other.validate(),
            Err("invalid provider binding record".into())
        );
    }

    let mut other = original.clone();
    other.revision = 0;
    assert!(other.validate().is_err());
    other.revision = original.revision;
    other.updated_at = "not-a-time".into();
    assert!(other.validate().is_err());
    other.updated_at = original.updated_at.clone();
    other.work = cma_sandbox_domain::binding::model::BindingWork::RetireCurrentConversations;
    assert!(other.validate().is_err());
}

#[test]
fn profile_transfer_requires_exact_typed_owners() {
    use cma_sandbox_domain::binding::{
        error::BindingError, transfer_records::ProfileTransferRequest,
    };
    use cma_types::{resource_access::ResourceOwner, SubjectId};

    let mut source = binding();
    source.binding_id = "source".into();
    let mut destination = binding();
    destination.binding_id = "destination".into();
    let request = ProfileTransferRequest {
        source_binding_id: source.binding_id.clone(),
        destination_binding_id: destination.binding_id.clone(),
        conversation_id: "conversation".into(),
        expected_agent_id: AgentId("agt_first".into()),
        expected_generation: source.generation,
        expected_destination_generation: destination.generation,
        expected_incarnation: 1,
        owner: ResourceOwner::Person {
            subject: source.owner.clone(),
        },
        manager: source.manager.clone(),
        operation_id: "a".repeat(64),
        request_digest: "b".repeat(64),
    };
    assert_eq!(source.resource_owner(), request.owner);
    assert!(request.authorize(&source, &destination).is_ok());
    assert!(matches!(
        request.authorize(&destination, &source),
        Err(BindingError::NotFound)
    ));
    destination.manager = SubjectId("different".into());
    assert!(matches!(
        request.authorize(&source, &destination),
        Err(BindingError::NotFound)
    ));
    destination.manager = source.manager.clone();
    source.profile.organization_owned = true;
    assert_ne!(source.resource_owner(), request.owner);
    assert!(matches!(
        request.authorize(&source, &destination),
        Err(BindingError::NotFound)
    ));
    destination.profile.organization_owned = true;
    let mut request = request;
    request.owner = ResourceOwner::Organization {
        subject: source.owner.clone(),
    };
    assert_eq!(source.resource_owner(), request.owner);
    assert!(request.authorize(&source, &destination).is_ok());
    destination.owner = SubjectId("different".into());
    assert!(matches!(
        request.authorize(&source, &destination),
        Err(BindingError::NotFound)
    ));
}
