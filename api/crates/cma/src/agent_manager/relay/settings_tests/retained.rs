use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    AgentWorker, AgentWorkerConfig, AgentWorkerDependencies, EmptyAgentSkillResolver,
    OnDemandAttachments,
};
use crate::sandbox::LiveAgentRegistry;
use crate::store::{retained_connection_agent, ReconnectAdapter};
use layer2_core::agent_ownership::WorkScope;
use cma_conversation_service::AgentOperationService;
use layer2_core::sandbox::{Agent, AgentStatus};
use std::time::SystemTime;
use tokio::sync::Notify;

struct Manager {
    replica: Replica,
    receiver: Arc<ReconnectAdapter>,
    registry: Arc<LiveAgentRegistry>,
    worker: Arc<AgentWorker>,
    wake: Arc<Notify>,
}

impl Manager {
    async fn open(name: &str, agent: &Agent) -> Self {
        let registry = Arc::new(LiveAgentRegistry::default());
        let replica =
            Replica::open_with_registry(name, true, agent.owner.as_str(), Some(registry.clone()))
                .await;
        let owner = replica.coordinator.as_ref().unwrap();
        let wake = Arc::new(Notify::new());
        let receiver = Arc::new(ReconnectAdapter::default());
        let worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: replica.store.clone(),
                adapter: receiver.clone(),
                skills: Arc::new(EmptyAgentSkillResolver),
                registry: registry.clone(),
                updates: DurableAgentUpdateRecorder::new(replica.store.clone()),
                operations: AgentOperationService::new(replica.store.clone(), registry.clone()),
            },
            AgentWorkerConfig::new(&owner.instance_id, "settings-fixture")
                .with_ownership(Some(owner.clone()))
                .with_command_wake(replica.store.agent_turn_terminal.clone())
                .with_lazy_idle_attachments(Arc::new(OnDemandAttachments::new(wake.clone()))),
        );
        Self {
            replica,
            receiver,
            registry,
            worker,
            wake,
        }
    }

    async fn sweep(&self, agent: &Agent) -> usize {
        let coordinator = self.replica.coordinator.as_ref().unwrap();
        let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
        let scope = WorkScope {
            member_instance_id: &coordinator.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: 1,
        };
        self.worker
            .scoped_connections(self.replica.store.clone())
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap()
    }

    async fn patch(&self, agent: &Agent) -> (StatusCode, Value) {
        let response = client()
            .patch(format!(
                "{}/api/v1/agents/{}/settings",
                self.replica.address, agent.id
            ))
            .header("idempotency-key", "apply-after-release")
            .json(&changed())
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap())
    }
}

async fn first_patch(peer: bool) {
    let (mongo, name, durable) =
        crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
    let agent = retained_connection_agent(&durable, "settings", AgentStatus::Ready).await;
    let old = Manager::open(&name, &agent).await;
    let previous = old.replica.coordinator.as_ref().unwrap().clone();
    let prior = previous.acquire(&agent.id).await.unwrap().unwrap();
    let managers = [
        Manager::open(&name, &agent).await,
        Manager::open(&name, &agent).await,
    ];
    for custody in previous.begin_drain().await {
        previous
            .handoff(&custody, async {
                old.registry.detach_owner(&custody.token);
                Ok(())
            })
            .await
            .unwrap();
    }
    assert!(!prior.is_current());
    let coordinator = managers[0].replica.coordinator.as_ref().unwrap();
    assert!(coordinator.store.owner(&agent.id).await.unwrap().is_none());
    let preferred =
        crate::agent_manager::relay::tests::preferred_member(coordinator.store.as_ref(), &agent.id)
            .await;
    let owner = managers
        .iter()
        .position(|m| m.replica.coordinator.as_ref().unwrap().instance_id == preferred)
        .unwrap();
    let ingress = if peer { 1 - owner } else { owner };
    assert_eq!(
        managers[owner].sweep(&agent).await,
        0,
        "idle home remains dormant"
    );
    let result = {
        let patch = managers[ingress].patch(&agent);
        tokio::pin!(patch);
        tokio::select! {
            result = &mut patch => panic!("first PATCH returned before requesting scoped recovery: {result:?}"),
            () = managers[owner].wake.notified() => {}
        }
        assert_eq!(managers[owner].sweep(&agent).await, 1);
        patch.await
    };
    assert_eq!(result.0, StatusCode::OK, "{}", result.1);
    assert_eq!(result.1["pending"], false);
    let acquired = coordinator.store.owner(&agent.id).await.unwrap().unwrap();
    assert!(acquired.token.epoch > prior.token.epoch);
    assert_eq!(acquired.token.instance_id, preferred);
    assert_eq!(managers[1 - ingress].patch(&agent).await, result);
    let after = durable.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(after.settings().model, "gpt-6");
    assert!(!after.settings_pending());
    assert_eq!(
        after.conversation.runtime_generation,
        agent.conversation.runtime_generation
    );
    assert_eq!(
        after.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(managers[owner].receiver.inputs.lock().unwrap().iter().filter(|input| matches!(input, layer3_adapter::ConversationInput::Configure {model, ..} if model == "gpt-6")).count(), 1);
    assert!(managers[1 - owner]
        .receiver
        .inputs
        .lock()
        .unwrap()
        .is_empty());
    assert!(old.receiver.inputs.lock().unwrap().is_empty());
    assert!(managers[owner]
        .replica
        .scopes
        .lock()
        .unwrap()
        .iter()
        .all(|token| token.as_ref() == Some(&acquired.token)));
    assert!(managers[1 - owner]
        .replica
        .scopes
        .lock()
        .unwrap()
        .is_empty());
    old.replica.close().await;
    for manager in managers {
        manager.replica.close().await;
    }
    mongo.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn retained_settings_first_patch_at_preferred_owner() {
    tokio::time::timeout(Duration::from_secs(30), first_patch(false))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn retained_settings_first_patch_at_peer() {
    tokio::time::timeout(Duration::from_secs(30), first_patch(true))
        .await
        .unwrap();
}
