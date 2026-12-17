use layer2_core::profiles::{content_digest, AgentProvider, ProfileCapacityBounds};
use layer2_core::sandbox::binding::{
    map_profile, BindingConversation, BindingState, BindingStore, BindingWork,
    ExistingBindingAgent, ProviderBinding,
};
use layer2_core::sandbox::{store::InMemorySandboxStore, Agent};
use layer2_core::SubjectId;

pub(super) async fn seed(
    store: &InMemorySandboxStore,
    agent: &Agent,
    id: &str,
) -> (ProviderBinding, BindingConversation) {
    let provider = AgentProvider::default();
    let profile = serde_json::json!({
        "schema_version": 1,
        "metadata": {"name": "offline-route", "owner": {"kind": "human", "subject": agent.owner.as_str()}, "provider": "registered"},
        "model": {"access": "managed", "service": provider.connection_services().managed, "api_type": "supported", "model": "test", "thinking_effort": "medium"},
        "permission": {"action_mode": "guarded"}, "context": {},
        "environment": {"size": {"cpu_cores": 1, "memory_gib": 2}, "workspace": {"type": "directory", "name": "project"}},
    });
    let digest = format!("sha256:{}", content_digest(&profile).unwrap());
    let plan = map_profile(
        profile,
        &digest,
        provider,
        "supported",
        ProfileCapacityBounds {
            min_cpu_millis: 250,
            max_cpu_millis: 8_000,
            min_memory_mib: 512,
            max_memory_mib: 16_384,
        },
    )
    .unwrap();
    let at = layer2_core::now_rfc3339();
    let mut binding = ProviderBinding::new(
        id.into(),
        SubjectId::new("fixture-manager"),
        plan,
        content_digest(&id).unwrap(),
        at.clone(),
    )
    .unwrap();
    binding.sandbox_id = agent.sandbox_id.clone();
    binding.workspace_id = agent.workspace_id.clone();
    binding.existing_agent = Some(ExistingBindingAgent {
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
    });
    binding.level = 1;
    binding.state = BindingState::Ready;
    binding.work = BindingWork::Idle;
    let conversation = BindingConversation::new(&binding, "fixture-route".into(), at).unwrap();
    store.save_binding(None, binding.clone()).await.unwrap();
    store
        .save_binding_conversation(binding.revision, None, conversation.clone())
        .await
        .unwrap();
    (binding, conversation)
}
