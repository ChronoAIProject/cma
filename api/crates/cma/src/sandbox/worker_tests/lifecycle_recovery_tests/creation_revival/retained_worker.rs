use super::*;
use crate::sandbox::agent_worker::support::effects::ScopedAgentOperations;
use crate::sandbox::agent_worker::support::lifecycle_failure::AgentStartupWrites;
use crate::sandbox::agent_worker::{AgentWorkerConfig, AgentWorkerDependencies};
use crate::store::agent_log_segments::startup_failure::MongoAgentStartupCustody;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION};

pub(super) struct RetainedWorker {
    pub(super) worker: Arc<AgentWorker>,
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) registry: Arc<LiveAgentRegistry>,
    pub(super) coordinator: Arc<OwnershipCoordinator>,
}

pub(in crate::sandbox::worker_tests::lifecycle_recovery_tests) const RETAINED_AGENT_MEMBER: &str =
    "retained-agent-fixture";

pub(super) async fn retained_worker(
    fixture: &FencedNativeFixture,
    image: &str,
    skills: Arc<dyn AgentSkillResolver>,
) -> RetainedWorker {
    let database = fixture.database();
    let store = Arc::new(
        MongoSandboxStore::open(database.client(), database.name())
            .await
            .unwrap()
            .enable_agent_ownership(RETAINED_AGENT_MEMBER.into())
            .await
            .unwrap(),
    );
    let ownership = store.agent_ownership.as_ref().unwrap().clone();
    let coordinator = OwnershipCoordinator::register(
        ownership.clone(),
        Member {
            instance_id: RETAINED_AGENT_MEMBER.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://retained-agent-fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    let registry = Arc::new(LiveAgentRegistry::default());
    registry.install_ownership(coordinator.clone());
    let mut config = AgentWorkerConfig::new(RETAINED_AGENT_MEMBER, "test")
        .with_ownership(Some(coordinator.clone()))
        .with_parent_readiness(store.agent_parent_ready.clone());
    config.retry_delay = Duration::from_secs(1);
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: fixture.adapter(image),
            skills,
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
            registry: registry.clone(),
        },
        config,
    );
    worker
        .install_scoped_operations(
            ScopedAgentOperations {
                controls: worker.mongo_controls(store.clone()),
                connections: worker.scoped_connections(store.clone()),
            },
            AgentStartupWrites::new(
                database.client().clone(),
                database.collection("agents"),
                Arc::new(MongoAgentStartupCustody::new(store.clone())),
                ownership,
            ),
            CodexConfig::default(),
        )
        .unwrap();
    RetainedWorker {
        worker,
        store,
        registry,
        coordinator,
    }
}
