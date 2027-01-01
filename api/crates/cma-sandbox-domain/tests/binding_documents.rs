use cma_sandbox_domain::binding::validation::{
    ConversationIdentity, Lifecycle, ProviderBindingIdentity, State, Work,
    conversation_identity_allowed, lifecycle_allowed, provider_binding_identity_allowed, valid_id,
    valid_sha256,
};
use cma_sandbox_domain::binding::{
    model::{BindingState, BindingWork, PreviousBindingEnvironment, ProviderBinding},
    profile::BindingProfilePlan,
};
use cma_sandbox_domain::credential::SandboxCredentialSource;
use cma_types::{CoreError, SandboxId, SubjectId, WorkspaceId};
use serde_json::json;

#[test]
fn binding_document_checks_retained_lifecycle() {
    let lifecycle = |state, work, previous| Lifecycle {
        generation: 2,
        revision: 1,
        level: 2,
        previous,
        borrowed_agent: None,
        state,
        work,
        has_environment: true,
        timestamps: Some((12, 12)),
    };
    assert!(lifecycle_allowed(lifecycle(State::Ready, Work::Idle, None)));
    assert!(!lifecycle_allowed(lifecycle(
        State::Ready,
        Work::Idle,
        Some(1)
    )));
    assert!(!lifecycle_allowed(lifecycle(
        State::Provisioning,
        Work::Idle,
        None
    )));
    assert!(lifecycle_allowed(lifecycle(
        State::Provisioning,
        Work::Other,
        Some(1)
    )));
    assert!(valid_id("binder_A-1", 1));
    assert!(!valid_id("binder A", 1));
    assert!(!valid_id("binder", 7));
    assert!(valid_id(&"a".repeat(128), 1));
    assert!(!valid_id(&"a".repeat(129), 1));
    let key = "ab01".repeat(16);
    assert!(valid_sha256(&key));
    assert!(!valid_sha256(&key.to_uppercase()));
    let binding = |profile_owner| ProviderBindingIdentity {
        binding: "binding_1",
        manager: "manager",
        owner: "subject",
        profile_owner,
        profile_digest: "pinned profile",
        retained_digest: "pinned profile",
        key_digest: &key,
    };
    assert!(provider_binding_identity_allowed(binding("subject")));
    assert!(!provider_binding_identity_allowed(binding("other")));
    for (endpoint, expected) in [
        ("https://example.test/tool", true),
        ("https://example.test/a b", false),
    ] {
        let source = SandboxCredentialSource::Binding {
            binding_id: "binding_1".into(),
            tool_endpoint: Some(endpoint.into()),
        };
        assert_eq!(source.validate(), expected);
    }
}

#[test]
fn binding_conversation_document_preserves_exact_partition_identity() {
    let identity = |generation, updated| ConversationIdentity {
        binding: "binding_1",
        conversation: "conversation_1",
        generation,
        revision: 1,
        owner: "subject",
        sandbox: "sandbox",
        workspace: "workspace",
        agent: "agent",
        worktree: "worktree",
        timestamps: Some((37, updated)),
    };
    assert!(conversation_identity_allowed(identity(1, 37)));
    assert!(!conversation_identity_allowed(identity(0, 37)));
    assert!(!conversation_identity_allowed(identity(1, 36)));
}

#[test]
fn binding_credential_retirement_checks_exact_held_target() {
    let profile: BindingProfilePlan = serde_json::from_value(json!({
        "owner": "subject",
        "name": "profile",
        "profile_digest": format!("sha256:{}", "ab".repeat(32)),
        "agent": {"thinking_effort": "high", "permission_level": "guarded"},
        "honoured": [],
        "refused": []
    }))
    .unwrap();
    let mut binding = ProviderBinding::new(
        "binding_1".into(),
        SubjectId::new("manager"),
        profile,
        "cd".repeat(32),
        "2026-01-01T00:00:00Z".into(),
    )
    .unwrap();
    let current = SandboxId("sbx_current".into());
    let previous = SandboxId("sbx_previous".into());
    let missing = SandboxId("sbx_previous_suffix".into());
    binding.sandbox_id = current.clone();
    binding.generation = 2;
    binding.previous = Some(PreviousBindingEnvironment {
        generation: 1,
        sandbox_id: previous.clone(),
        workspace_id: WorkspaceId("wks_previous".into()),
        retire_sandbox: true,
    });
    let refused = |binding: &ProviderBinding, target: &SandboxId| {
        assert!(matches!(
            binding.require_credential_retirement(target),
            Err(CoreError::InvalidState(reason)) if reason == "binding does not retire credentials"
        ));
    };
    binding.state = BindingState::Retired;
    binding.work = BindingWork::RetireCurrentSandbox;
    binding.require_credential_retirement(&current).unwrap();
    refused(&binding, &previous);
    binding.state = BindingState::Failed {
        reason: "unavailable".into(),
    };
    refused(&binding, &current);

    binding.work = BindingWork::RetirePreviousSandbox;
    binding.require_credential_retirement(&previous).unwrap();
    refused(&binding, &current);
    refused(&binding, &missing);
    binding.previous.as_mut().unwrap().retire_sandbox = false;
    refused(&binding, &previous);
    binding.previous.as_mut().unwrap().sandbox_id = current.clone();
    refused(&binding, &current);
    binding.previous = None;
    refused(&binding, &previous);
    binding.state = BindingState::Retired;
    binding.work = BindingWork::Idle;
    refused(&binding, &current);

    binding.work = BindingWork::RetireCurrentSandbox;
    binding.revision = 0;
    assert!(matches!(
        binding.require_credential_retirement(&current),
        Err(CoreError::InvalidState(reason)) if reason == "invalid provider binding record"
    ));
}
