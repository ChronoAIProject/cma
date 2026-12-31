use super::*;
use crate::agent_manager::shard_router::DispatchFixture;

type WrapBackend = Box<dyn FnOnce(InMemoryHostedBackend) -> Arc<dyn HostedBackend>>;

impl ScopedDeleteFixture {
    pub(in crate::sandbox::agent_worker_tests) async fn new() -> Self {
        Self::with_runtime(None).await
    }

    pub(in crate::sandbox::agent_worker_tests) async fn with_runtime(
        wrap: Option<WrapBackend>,
    ) -> Self {
        Self::with_runtime_home(wrap, false).await
    }

    /// With `native_pool_home`, the retained Home carries an exact native-pool
    /// claim, which a numbered retained Pause of the parent Sandbox requires.
    pub(in crate::sandbox::agent_worker_tests) async fn with_runtime_home(
        wrap: Option<WrapBackend>,
        native_pool_home: bool,
    ) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("C5b requires a disposable MongoDB replica set");
        let client = Client::with_uri_str(&uri).await.unwrap();
        Self::with_client_home(client, wrap, native_pool_home, false).await
    }

    pub(in crate::sandbox::agent_worker_tests) async fn with_client(
        client: Client,
        wrap: Option<WrapBackend>,
    ) -> Self {
        Self::with_client_home(client, wrap, false, false).await
    }

    pub(super) async fn with_member_write_admission(client: Client) -> Self {
        Self::with_client_home(client, None, false, true).await
    }

    async fn with_client_home(
        client: Client,
        wrap: Option<WrapBackend>,
        native_pool_home: bool,
        member_write_admission: bool,
    ) -> Self {
        const MEMBER: &str = "fixture-member";
        let name = format!("c5b_delete_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        MongoAgentOwnership::open(&client, &name).await.unwrap();
        let store = Arc::new(
            MongoSandboxStore::open(&client, &name)
                .await
                .unwrap()
                .enable_agent_ownership_with_admission(MEMBER.into(), member_write_admission)
                .await
                .unwrap(),
        );
        let ownership = store.agent_ownership.as_ref().unwrap().clone();
        let coordinator = OwnershipCoordinator::register(
            ownership.clone(),
            Member {
                instance_id: MEMBER.into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://fixture.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 8,
            },
        )
        .await
        .unwrap();
        let skills = Arc::new(EmptyAgentSkillResolver);
        let mut harness = if native_pool_home {
            Harness::with_store_native_pool_home(store.clone(), skills.clone(), 2).await
        } else {
            Harness::with_store_services_home(store.clone(), skills.clone(), 2, None, true).await
        };
        harness.now = SystemTime::now();
        if let Some(wrap) = wrap {
            let sandbox = store
                .get_sandbox(&harness.workspace.sandbox_id)
                .await
                .unwrap()
                .unwrap();
            harness.adapter = Arc::new(skill_home::with_bound_home(
                CodexAdapter::new(wrap(harness.backend.clone()), CodexSandboxSpec::default()),
                sandbox.lifecycle.home.as_deref().unwrap(),
            ));
        }
        let worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: store.clone(),
                adapter: harness.adapter.clone(),
                skills,
                registry: harness.registry.clone(),
                updates: harness.updates.clone(),
                operations: AgentOperationService::new(store.clone(), harness.registry.clone()),
            },
            AgentWorkerConfig::new(MEMBER, DEPLOYMENT_ID).with_ownership(Some(coordinator.clone())),
        );
        let attachments = Arc::new(ObservedAttachments::default());
        let controls = worker.mongo_controls(store.clone());
        worker
            .install_scoped_operations(
                ScopedAgentOperations {
                    controls,
                    connections: attachments.clone(),
                },
                AgentStartupWrites::new(
                    client,
                    database.collection("agents"),
                    Arc::new(MongoAgentStartupCustody::new(store)),
                    ownership,
                ),
                layer3_adapter::codex::CodexConfig::default(),
            )
            .unwrap();
        Self {
            database,
            harness,
            worker,
            routing: DispatchRouting::fixture(),
            coordinator,
            attachments,
        }
    }
}
