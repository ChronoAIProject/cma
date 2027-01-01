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
    #[derive(Debug, serde::Deserialize)]
    #[serde(rename = "ConversationResetFormat", rename_all = "snake_case")]
    enum OriginalResetFormat {
        V1,
    }

    let binding = binding();
    let mut stored = serde_json::to_value(&binding).unwrap();
    assert!(stored.get("reset_format").is_none());
    stored["reset_format"] = serde_json::json!("v1");
    let promoted: ProviderBinding = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(promoted.reset_format, Some(ConversationResetFormat::V1));
    assert_eq!(serde_json::to_value(&promoted).unwrap(), stored);
    assert_ne!(binding, promoted);
    for rejected in [serde_json::Value::Null, serde_json::json!("v2")] {
        let expected = serde_json::from_value::<OriginalResetFormat>(rejected.clone())
            .unwrap_err()
            .to_string();
        stored["reset_format"] = rejected;
        assert_eq!(
            serde_json::from_value::<ProviderBinding>(stored.clone())
                .unwrap_err()
                .to_string(),
            expected,
        );
    }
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

#[test]
fn launch_credential_endpoint_has_a_byte_limit() {
    use cma_sandbox_domain::binding::endpoint::valid_tool_endpoint;

    assert!(valid_tool_endpoint(&"é".repeat(2048)));
    assert!(!valid_tool_endpoint(&"é".repeat(2049)));
    for invalid in ["", "a b", "a\u{2003}b", "a\u{0080}b", "a\u{007f}b"] {
        assert!(!valid_tool_endpoint(invalid));
    }
}

#[test]
fn provider_binding_validates_original_profile_and_hierarchy() {
    use cma_sandbox_domain::binding::{
        profile::BindingFieldRefusal, retained_authority::BindingGenerationGuard,
    };
    use cma_types::WorkspaceId;

    let mut original = binding();
    original.level = 1;
    original.key_sha256 = "a".repeat(64);
    original.profile_digest = format!("sha256:{}", "b".repeat(64));
    original.profile.profile_digest = original.profile_digest.clone();
    original.profile.configuration_digest = Some(format!("sha256:{}", "c".repeat(64)));
    original.profile.queue_lifetime_seconds = Some(86_400);
    original.tool_endpoint = Some("https://tool.example.test".into());
    original.generation_guard = Some(BindingGenerationGuard {
        generation: original.generation,
        operation_id: format!("bprep_{}", "d".repeat(64)),
    });
    original.profile.honoured = vec!["first".into(), "second".into()];
    original.honoured.clone_from(&original.profile.honoured);
    original.profile.refused = vec![BindingFieldRefusal {
        field: "a field".into(),
        reason: "refusal".into(),
    }];
    original.refused.clone_from(&original.profile.refused);
    assert_eq!(original.validate(), Ok(()));

    let mut changed = original.clone();
    changed.honoured.swap(0, 1);
    assert!(changed.validate().is_err());
    let mut changed = original.clone();
    changed.refused[0].reason = "another refusal".into();
    assert!(changed.validate().is_err());
    let mut changed = original.clone();
    changed.profile.queue_lifetime_seconds = Some(86_401);
    assert!(changed.validate().is_err());
    let mut changed = original.clone();
    changed.tool_endpoint = Some("https://tool.example.test/a b".into());
    assert!(changed.validate().is_err());
    let mut changed = original.clone();
    changed.generation_guard.as_mut().unwrap().generation += 1;
    assert!(changed.validate().is_err());
    let mut changed = original;
    changed.workspace_id = WorkspaceId(String::new());
    assert_eq!(
        changed.validate(),
        Err("invalid provider binding record".into())
    );
}

#[test]
fn borrowed_binding_reconfigure_preserves_runtime_and_revision_order() {
    let mut original = binding();
    original.level = 1;
    original.key_sha256 = "a".repeat(64);
    original.profile_digest = format!("sha256:{}", "b".repeat(64));
    original.profile.profile_digest = original.profile_digest.clone();
    original.profile.configuration_digest = Some(format!("sha256:{}", "c".repeat(64)));
    original.honoured.clone_from(&original.profile.honoured);
    assert!(original.validate().is_ok());

    let time = "2026-01-01T00:00:01Z".to_owned();
    let mut metadata = original.profile.clone();
    metadata.name = "new name".into();
    assert!(original
        .reconfigure(metadata.clone(), original.key_sha256.clone(), time.clone())
        .is_err());
    metadata.queue_lifetime_seconds = Some(20);
    assert!(original
        .reconfigure(metadata.clone(), "x".repeat(64), time.clone())
        .is_err());
    let updated = original
        .reconfigure(metadata.clone(), original.key_sha256.clone(), time.clone())
        .unwrap();
    assert_eq!(updated.profile.name, "new name");
    assert_eq!(updated.generation, original.generation);
    assert_eq!(updated.revision, original.revision + 1);
    assert_eq!(updated.updated_at, time);

    metadata.configuration_digest = Some(format!("sha256:{}", "d".repeat(64)));
    assert!(original
        .reconfigure(metadata, original.key_sha256.clone(), time.clone())
        .is_err());

    let mut exhausted = original.clone();
    exhausted.revision = u64::MAX;
    assert_eq!(
        exhausted.advance_revision(time),
        Err("binding revision exhausted".into())
    );
    assert_eq!(exhausted.updated_at, original.updated_at);
    let old_revision = original.revision;
    assert_eq!(
        original.advance_revision("invalid".into()),
        Err("invalid provider binding record".into())
    );
    assert_eq!(original.revision, old_revision + 1);
    assert_eq!(original.updated_at, "invalid");
}

#[test]
fn binding_conversation_starts_only_from_ready_with_original_custody() {
    use cma_sandbox_domain::binding::model::{BindingConversation, BindingConversationState};

    let mut original = binding();
    let time = "2026-01-01T00:00:00Z".to_owned();
    for state in [
        BindingState::Provisioning,
        BindingState::Failed {
            reason: "failed".into(),
        },
        BindingState::Retired,
    ] {
        original.state = state;
        assert_eq!(
            BindingConversation::new(&original, "requested-conversation".into(), time.clone()),
            Err("binding is not ready".into())
        );
    }

    original.state = BindingState::Ready;
    let existing = original.existing_agent.as_ref().unwrap();
    let borrowed =
        BindingConversation::new(&original, "requested-conversation".into(), time.clone()).unwrap();
    assert!(borrowed.borrowed);
    assert_eq!(borrowed.state, BindingConversationState::Ready);
    assert_eq!(borrowed.conversation_id, "existing_agent");
    assert_eq!(borrowed.agent_id, existing.agent_id);
    assert_eq!(borrowed.worktree_id, existing.worktree_id);
    assert_eq!(borrowed.generation, original.generation);
    assert_eq!(borrowed.revision, 1);
    assert_eq!(borrowed.created_at, time);

    original.existing_agent = None;
    let provision =
        BindingConversation::new(&original, "requested-conversation".into(), time).unwrap();
    assert!(!provision.borrowed);
    assert_eq!(provision.state, BindingConversationState::Provisioning);
    assert_eq!(provision.conversation_id, "requested-conversation");
    assert!(!provision.agent_id.as_str().is_empty());
    assert!(!provision.worktree_id.as_str().is_empty());
}

#[test]
fn binding_construction_preserves_initial_stage_and_custody() {
    use cma_sandbox_domain::binding::model::BindingWork;

    let original = binding();
    let mut profile = original.profile.clone();
    profile.profile_digest = format!("sha256:{}", "b".repeat(64));
    let endpoint = Some("https://tool.example.test".to_owned());
    let create = |profile| {
        ProviderBinding::new_with_tool_endpoint(
            original.binding_id.clone(),
            original.manager.clone(),
            profile,
            "a".repeat(64),
            endpoint.clone(),
            original.created_at.clone(),
        )
        .unwrap()
    };
    let failed = create(profile.clone());
    assert_eq!(
        failed.state,
        BindingState::Failed {
            reason: "environment is required".into()
        }
    );
    assert_eq!(failed.work, BindingWork::Idle);
    assert_eq!(failed.profile, profile);
    assert_eq!(failed.tool_endpoint, endpoint);
    assert_eq!(failed.manager, original.manager);
    assert_eq!(failed.owner, profile.owner);
    assert_eq!(failed.revision, 1);
    assert_eq!(failed.generation, 1);
    assert!(failed.generation_guard.is_none());
    assert!(failed.previous.is_none());
    assert!(failed.existing_agent.is_none());

    profile.environment = Some(
        serde_json::from_value(serde_json::json!({
            "sandbox": {
                "cpu_millis": 1000,
                "memory_mib": 2048,
                "agent_provider": "codex",
                "model_access": "chronoai_managed",
                "max_workspaces": 4,
                "max_agents_per_workspace": 8
            },
            "workspace": {
                "location": {"type": "directory", "name": "project"},
                "name": "project"
            }
        }))
        .unwrap(),
    );
    let ready = create(profile.clone());
    assert_eq!(ready.state, BindingState::Provisioning);
    assert_eq!(ready.work, BindingWork::AwaitingCredential);
    assert_eq!(ready.honoured, profile.honoured);
    assert_eq!(ready.refused, profile.refused);
    assert_eq!(ready.profile, profile);
    assert!(!ready.sandbox_id.as_str().is_empty());
    assert!(!ready.workspace_id.as_str().is_empty());
    assert_eq!(ready.updated_at, original.created_at);
}
