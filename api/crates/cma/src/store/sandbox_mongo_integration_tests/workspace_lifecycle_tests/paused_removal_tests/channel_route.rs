use super::*;
use layer2_core::profiles::{content_digest, AgentProvider, ProfileCapacityBounds};
use layer2_core::sandbox::binding::{
    map_profile, BindingConversation, BindingState, BindingWork, ExistingBindingAgent,
    ProviderBinding,
};

pub(super) async fn seed(
    store: &MongoSandboxStore,
    database: &mongodb::Database,
    agent: &Agent,
    at: &str,
) -> ProviderBinding {
    let profile = serde_json::json!({
        "schema_version": 1,
        "metadata": {
            "name": "offline-route-fixture",
            "owner": {"kind": "human", "subject": agent.owner.as_str()},
            "provider": "registered",
        },
        "model": {
            "access": "managed", "service": AgentProvider::default().connection_services().managed,
            "api_type": "supported", "model": "test", "thinking_effort": "medium",
        },
        "permission": {"action_mode": "guarded"}, "context": {},
        "environment": {
            "size": {"cpu_cores": 1, "memory_gib": 2},
            "workspace": {"type": "directory", "name": "project"},
        },
    });
    let digest = format!("sha256:{}", content_digest(&profile).unwrap());
    let plan = map_profile(
        profile,
        &digest,
        AgentProvider::default(),
        "supported",
        ProfileCapacityBounds {
            min_cpu_millis: 250,
            max_cpu_millis: 8000,
            min_memory_mib: 512,
            max_memory_mib: 16384,
        },
    )
    .unwrap();
    let mut binding = ProviderBinding::new(
        "offline-fixture-binding".into(),
        SubjectId::new("fixture-manager"),
        plan,
        "e".repeat(64),
        at.into(),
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
    let conversation =
        BindingConversation::new(&binding, "fixture-route".into(), at.into()).unwrap();
    store
        .seed_agent_delete_binding(&binding, &conversation)
        .await
        .unwrap();
    database.collection::<Document>("bots").insert_one(doc! {
        "_id": "offline-fixture-bot", "owner": agent.owner.as_str(), "revision": 1_i64, "deleted": false,
        "bot": {
            "bot_id": "offline-fixture-bot", "owner": agent.owner.as_str(), "revision": 1_i64, "state": "active",
            "request": {"connection_ref": "fixture-connection"},
            "resources": {"channel": {
                "channel_id": "offline-fixture-channel", "binding_id": &binding.binding_id, "version": 7_i64,
            }},
        },
    }).await.unwrap();
    binding
}
