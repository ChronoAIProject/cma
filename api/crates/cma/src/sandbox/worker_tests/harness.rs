use super::*;
use layer2_core::sandbox::store::{AgentConversationUpdateStore, SandboxLifecycleStore};
use layer2_core::sandbox::AgentOperationStore;
use layer3_adapter::hosted::{HostedBackend, RuntimeBackends, RuntimeRoutingStore};
use layer3_adapter::RoutedHomeVolumes;

mod numbered_create;
pub(in crate::sandbox) use numbered_create::NumberedFixtureOperation;
mod workspace_profiles;
pub(in crate::sandbox) use workspace_profiles::FixtureWorkspaceProfiles;

pub(crate) struct WorkspaceRecorder {
    pub(crate) actions: ActionLog,
}

#[async_trait::async_trait]
impl ProfileWorkspaceProvisioner for WorkspaceRecorder {
    async fn create_profile_workspace(
        &self,
        _sandbox: &Sandbox,
        _runtime: &RuntimeHandle,
        profile: &WorkspaceProfileRef,
        index: u16,
        _operation_id: &str,
    ) -> Result<(), SandboxDependencyError> {
        self.actions
            .push(format!("workspace:{index}:{}", profile.id));
        Ok(())
    }
}

pub(crate) struct AgentStopRecorder {
    pub(crate) actions: ActionLog,
}

#[async_trait::async_trait]
impl LiveAgentStopper for AgentStopRecorder {
    async fn stop_live_agents(
        &self,
        _sandbox: &Sandbox,
        _runtime: Option<&RuntimeHandle>,
        _operation_id: &str,
    ) -> Result<(), SandboxDependencyError> {
        self.actions.push("stop-agents");
        Ok(())
    }
}

struct FixtureRuntimeRoute;

#[async_trait::async_trait]
impl RuntimeRoutingStore for FixtureRuntimeRoute {
    async fn select(
        &self,
        _sandbox: &str,
        _generation: u64,
        _default_new: bool,
    ) -> layer3_adapter::Result<bool> {
        Ok(false)
    }
}

fn routed_fixture_adapter(
    backend: Arc<dyn HostedBackend>,
    home_routes: Arc<RoutedHomeVolumes>,
) -> CodexAdapter {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = runtime_image();
    CodexAdapter::with_backend(
        RuntimeBackends {
            agent_sandbox: None,
            opensandbox: Some(backend),
            allocate_agent_sandbox: false,
            routing: Arc::new(FixtureRuntimeRoute),
            home_routes: Some(home_routes.clone()),
        },
        spec,
    )
    .with_home_volumes(home_routes)
}

pub(in crate::sandbox) struct Harness {
    pub(super) store: Arc<InMemorySandboxStore>,
    pub(super) service: Arc<SandboxService>,
    pub(in crate::sandbox) worker: Arc<SandboxWorker>,
    pub(super) credentials: Arc<MemoryCredentials>,
    pub(super) backend: InMemoryHostedBackend,
    home_routes: Arc<RoutedHomeVolumes>,
    pub(super) adapter: Arc<dyn SandboxAdapter>,
    pub(super) registry: Arc<LiveAgentRegistry>,
    pub(super) actions: ActionLog,
    pub(super) reference: SandboxProfileRef,
    pub(super) policy: SandboxPolicy,
    numbered_create: Arc<numbered_create::NumberedCreateFixture>,
}

impl Harness {
    pub(in crate::sandbox) async fn new(
        commands: Vec<String>,
        workspace_count: u16,
        retention: Duration,
    ) -> Self {
        Self::new_with_retry_delay(commands, workspace_count, retention, Duration::from_secs(5))
            .await
    }

    pub(super) async fn new_with_retry_delay(
        commands: Vec<String>,
        workspace_count: u16,
        retention: Duration,
        retry_delay: Duration,
    ) -> Self {
        let profiles = Arc::new(InMemoryProfileStore::default());
        let mut workspace_profiles = Vec::new();
        for index in 0..workspace_count {
            workspace_profiles.push(seed_workspace_profile(&profiles, index).await);
        }
        let pinned_profiles =
            Arc::new(FixtureWorkspaceProfiles::capture(&profiles, &workspace_profiles).await);
        let reference = seed_sandbox_profile(&profiles, commands, workspace_profiles).await;
        let store = Arc::new(InMemorySandboxStore::default());
        let numbered_create =
            numbered_create::NumberedCreateFixture::new(store.clone(), pinned_profiles);
        let policy = SandboxPolicy {
            max_sandboxes_per_owner: 10,
            max_sandboxes_per_visitor: 1,
            inactivity_pause_after_seconds: 15 * 60,
            checkpoint_interval_seconds: layer2_core::DEFAULT_CHECKPOINT_INTERVAL_SECONDS,
            retention_grace: retention,
            baseline_services: vec![ServiceId::new("baseline-model")],
        };
        let service = SandboxService::new(
            store.clone(),
            profiles,
            policy.clone(),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        );
        let actions = ActionLog::default();
        let credentials = MemoryCredentials::new(actions.clone());
        let backend = InMemoryHostedBackend::default();
        let homes = home_tests::Homes::with_store(store.clone(), backend.clone());
        let home_routes = Arc::new(
            RoutedHomeVolumes::new(Some((homes, home_tests::home_policy())), None).unwrap(),
        );
        let adapter: Arc<dyn SandboxAdapter> = Arc::new(routed_fixture_adapter(
            Arc::new(backend.clone()),
            home_routes.clone(),
        ));
        let registry = Arc::new(LiveAgentRegistry::default());
        let dependencies = SandboxWorkerDependencies {
            store: store.clone(),
            adapter: Arc::clone(&adapter),
            credentials: credentials.clone(),
            workspaces: Arc::new(WorkspaceRecorder {
                actions: actions.clone(),
            }),
            registry: registry.clone(),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
        };
        let mut config =
            SandboxWorkerConfig::new("worker-a", "test", runtime_image(), policy.clone())
                .with_home_policy(Some(home_tests::home_policy()));
        config.lease_duration = Duration::from_secs(60);
        config.retry_delay = retry_delay;
        let worker = SandboxWorker::new(dependencies, config);
        worker
            .install_fixture_operations(numbered_create.clone())
            .unwrap();
        let harness = Self {
            store,
            service,
            worker,
            credentials,
            backend,
            home_routes,
            adapter,
            registry,
            actions,
            reference,
            policy,
            numbered_create,
        };
        crate::sandbox::worker::lifecycle::register_numbered_pause_revive_fixture(&harness);
        harness
    }

    pub(in crate::sandbox) fn adapter_with_hosted_backend(
        &self,
        backend: Arc<dyn HostedBackend>,
    ) -> CodexAdapter {
        routed_fixture_adapter(backend, self.home_routes.clone())
    }

    pub(in crate::sandbox) fn install_numbered_fixture(&self, worker: &SandboxWorker) {
        worker
            .install_fixture_operations(self.numbered_create.clone())
            .unwrap();
    }

    pub(in crate::sandbox) fn register_numbered_fixture_operation(
        &self,
        kind: MajorOpKind,
        effect: Arc<dyn NumberedFixtureOperation>,
    ) {
        self.numbered_create.register(kind, effect);
    }

    pub(in crate::sandbox) fn worker_without_numbered_fixture(&self) -> Arc<SandboxWorker> {
        let dependencies = self.worker_dependencies(
            self.store.clone(),
            self.adapter.clone(),
            self.credentials.clone(),
        );
        let config =
            SandboxWorkerConfig::new("worker-a", "test", runtime_image(), self.policy.clone());
        SandboxWorker::new(dependencies, config)
    }

    pub(super) async fn create(&self) -> Sandbox {
        self.service
            .create(
                &caller(
                    "owner",
                    [
                        Capability::CreateSandbox,
                        Capability::UseOwnSandboxes,
                        Capability::DeleteOwnSandbox,
                    ],
                ),
                CreateSandbox {
                    profile: self.reference.clone(),
                    name: None,
                    confirmed_digest: None,
                    origin: SandboxOrigin::Manual,
                },
            )
            .await
            .unwrap()
    }

    pub(super) async fn stored(&self, id: &SandboxId) -> Sandbox {
        self.store.get_sandbox(id).await.unwrap().unwrap()
    }

    pub(super) async fn run(&self, id: &SandboxId, now: SystemTime) {
        assert!(self.worker.run_one(id, now).await.unwrap());
    }

    pub(super) async fn drive_active(&self, id: &SandboxId, now: SystemTime) -> Sandbox {
        loop {
            let sandbox = self.stored(id).await;
            if sandbox.status == SandboxStatus::Active {
                return sandbox;
            }
            self.run(id, now).await;
        }
    }

    pub(super) fn worker_with(
        &self,
        holder: &str,
        credentials: Arc<dyn SandboxCredentialController>,
        lease_duration: Duration,
    ) -> Arc<SandboxWorker> {
        self.worker_with_policy_source(
            holder,
            credentials,
            lease_duration,
            Arc::new(self.policy.clone()),
        )
    }

    pub(super) fn worker_with_policy_source(
        &self,
        holder: &str,
        credentials: Arc<dyn SandboxCredentialController>,
        lease_duration: Duration,
        policy: Arc<dyn SandboxPolicySource>,
    ) -> Arc<SandboxWorker> {
        self.worker_with_execution(
            holder,
            credentials,
            lease_duration,
            policy,
            Default::default(),
        )
    }

    pub(super) fn worker_with_execution(
        &self,
        holder: &str,
        credentials: Arc<dyn SandboxCredentialController>,
        lease_duration: Duration,
        policy: Arc<dyn SandboxPolicySource>,
        execution: layer2_core::sandbox::ProvisioningExecution,
    ) -> Arc<SandboxWorker> {
        let dependencies =
            self.worker_dependencies(self.store.clone(), self.adapter.clone(), credentials);
        let mut config =
            SandboxWorkerConfig::with_policy_source(holder, "test", runtime_image(), policy)
                .with_execution(execution)
                .with_home_policy(Some(home_tests::home_policy()));
        config.lease_duration = lease_duration;
        config.retry_delay = Duration::from_secs(5);
        let worker = SandboxWorker::new(dependencies, config);
        self.install_numbered_fixture(&worker);
        worker
    }

    pub(super) fn worker_with_adapter(
        &self,
        holder: &str,
        adapter: Arc<dyn SandboxAdapter>,
    ) -> Arc<SandboxWorker> {
        self.worker_with_runtime_image(holder, adapter, &runtime_image())
    }

    pub(super) fn worker_with_runtime_image(
        &self,
        holder: &str,
        adapter: Arc<dyn SandboxAdapter>,
        image: &str,
    ) -> Arc<SandboxWorker> {
        let dependencies =
            self.worker_dependencies(self.store.clone(), adapter, self.credentials.clone());
        let mut config = SandboxWorkerConfig::new(holder, "test", image, self.policy.clone())
            .with_home_policy(Some(home_tests::home_policy()));
        config.lease_duration = Duration::from_secs(60);
        config.retry_delay = Duration::from_secs(5);
        let worker = SandboxWorker::new(dependencies, config);
        self.install_numbered_fixture(&worker);
        worker
    }

    /// Use the selected store for worker transitions, output, and commands.
    pub(super) fn worker_dependencies<S>(
        &self,
        store: Arc<S>,
        adapter: Arc<dyn SandboxAdapter>,
        credentials: Arc<dyn SandboxCredentialController>,
    ) -> SandboxWorkerDependencies
    where
        S: SandboxLifecycleStore + AgentConversationUpdateStore + AgentOperationStore + 'static,
    {
        SandboxWorkerDependencies {
            store: store.clone(),
            adapter,
            credentials,
            workspaces: Arc::new(WorkspaceRecorder {
                actions: self.actions.clone(),
            }),
            registry: self.registry.clone(),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store, self.registry.clone()),
        }
    }
}

pub(in crate::sandbox) mod fenced_mongo;
