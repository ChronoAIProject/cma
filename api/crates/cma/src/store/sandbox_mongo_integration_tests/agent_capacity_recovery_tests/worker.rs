use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    AgentWorker, AgentWorkerConfig, AgentWorkerDependencies, EmptyAgentSkillResolver,
};
use crate::sandbox::LiveAgentRegistry;
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::{AgentOperationService, DurableAgentUpdateRecorder};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::hosted::InMemoryHostedBackend;
use std::time::SystemTime;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn parent_pacing_worker_flag_only_changes_parent_observation_path() {
    let (client, name) = database("capacity_pacing_worker").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent =
        super::pacing::settle_fixture(&store, ready_conversation_fixture(&store, "parent").await)
            .await;
    let store = Arc::new(
        store
            .enable_agent_ownership("capacity-worker".into())
            .await
            .unwrap(),
    );
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: "capacity-worker".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 32,
        },
    )
    .await
    .unwrap();
    let placement = store.fixture_agent_placement(&agent).await;
    let buckets = [layer2_core::sandbox_shard_id(placement.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "capacity-worker",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let mut parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    parent.status = SandboxStatus::Failed;
    parent.failure = Some(TypedFailure {
        class: "fixture_parent_failed".into(),
        detail: "fixture".into(),
    });
    parent.revision += 1;
    store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set":
                crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()
            },
        )
        .await
        .unwrap();

    for enabled in [false, true] {
        let registry = Arc::new(LiveAgentRegistry::default());
        registry.install_ownership(coordinator.clone());
        let worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: store.clone(),
                adapter: Arc::new(CodexAdapter::with_backend(
                    InMemoryHostedBackend::default(),
                    CodexSandboxSpec::default(),
                )),
                skills: Arc::new(EmptyAgentSkillResolver),
                updates: DurableAgentUpdateRecorder::new(store.clone()),
                operations: AgentOperationService::new(store.clone(), registry.clone()),
                registry,
            },
            AgentWorkerConfig::new("capacity-worker", "capacity-test")
                .with_ownership(Some(coordinator.clone()))
                .with_parent_not_ready_pacing(enabled),
        );
        let connections = worker.scoped_connections(store.clone());
        assert_eq!(
            connections
                .reconcile_in(&scope, SystemTime::now())
                .await
                .unwrap(),
            0
        );
        let row = store
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let refusal = row
            .get_document(super::pacing::FIELD)
            .ok()
            .map(|marker| marker.get_str("class").unwrap());
        assert_eq!(refusal, enabled.then_some("agent_parent_not_ready"));
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert!(store
            .agent_log(&agent.id, agent.conversation.last_seq, 10)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
    }
    client.database(&name).drop().await.unwrap();
}
