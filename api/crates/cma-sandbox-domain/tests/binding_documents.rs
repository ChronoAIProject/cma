use cma_sandbox_domain::binding::validation::{
    ConversationIdentity, Lifecycle, ProviderBindingIdentity, State, Work,
    conversation_identity_allowed, lifecycle_allowed, provider_binding_identity_allowed, valid_id,
    valid_sha256,
};
use cma_sandbox_domain::credential::SandboxCredentialSource;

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
