use super::*;

use layer3_adapter::wire::v4::{
    InstallSkillRequest, InstallSkillResponse, OpenAgentCompleteRequest, OpenAgentCompleteResponse,
};

/// Fail a typed mutation before it reaches the in-memory receiver.
pub(super) struct MutationFaults {
    inner: Arc<dyn SandboxAdapter>,
    open: Mutex<Option<OpenFault>>,
    skill: Mutex<VecDeque<AdapterError>>,
    pub(super) refused_skills: Mutex<Vec<(RuntimeHandle, InstallSkillRequest)>>,
}

enum OpenFault {
    Refuse(AdapterError),
    LoseReceipt,
}

impl MutationFaults {
    pub(super) fn new(inner: Arc<dyn SandboxAdapter>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            open: Mutex::new(None),
            skill: Mutex::new(VecDeque::new()),
            refused_skills: Mutex::new(Vec::new()),
        })
    }

    pub(super) fn refuse_skill(&self, error: AdapterError) {
        self.skill.lock().unwrap().push_back(error);
    }

    fn refuse_open(&self, error: AdapterError) {
        *self.open.lock().unwrap() = Some(OpenFault::Refuse(error));
    }

    pub(super) fn lose_open_receipt(&self) {
        *self.open.lock().unwrap() = Some(OpenFault::LoseReceipt);
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for MutationFaults {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        self.inner.capabilities()
    }

    fn home_volumes(&self) -> Option<&dyn layer3_adapter::HomeVolumeStore> {
        self.inner.home_volumes()
    }

    fn verify_retained_home_route(
        &self,
        handle: &RuntimeHandle,
        home: &layer3_adapter::HomeVolumeRequest,
    ) -> layer3_adapter::Result<()> {
        self.inner.verify_retained_home_route(handle, home)
    }

    async fn provision(&self, spec: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(spec).await
    }

    async fn inspect_runtime(
        &self,
        request: &layer3_adapter::RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeInspection>> {
        self.inner.inspect_runtime(request).await
    }

    async fn runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeStatus> {
        self.inner.runtime_status(handle).await
    }

    async fn open_agent_complete(
        &self,
        handle: &RuntimeHandle,
        request: &OpenAgentCompleteRequest,
    ) -> layer3_adapter::Result<OpenAgentCompleteResponse> {
        let failure = self.open.lock().unwrap().take();
        match failure {
            Some(OpenFault::Refuse(error)) => Err(error),
            Some(OpenFault::LoseReceipt) => {
                self.inner.open_agent_complete(handle, request).await?;
                Err(AdapterError::Unavailable(
                    "synthetic lost Open reply".into(),
                ))
            }
            None => self.inner.open_agent_complete(handle, request).await,
        }
    }

    async fn install_skill(
        &self,
        handle: &RuntimeHandle,
        request: &InstallSkillRequest,
    ) -> layer3_adapter::Result<InstallSkillResponse> {
        let failure = self.skill.lock().unwrap().pop_front();
        if let Some(error) = failure {
            self.refused_skills
                .lock()
                .unwrap()
                .push((handle.clone(), request.clone()));
            return Err(error);
        }
        self.inner.install_skill(handle, request).await
    }

    async fn stop_agent(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::wire::v4::StopAgentRequest,
    ) -> layer3_adapter::Result<layer3_adapter::wire::v4::StopAgentResponse> {
        self.inner.stop_agent(handle, request).await
    }

    async fn purge_agent_slot(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::wire::v4::PurgeAgentSlotRequest,
    ) -> layer3_adapter::Result<layer3_adapter::wire::v4::PurgeAgentSlotResponse> {
        self.inner.purge_agent_slot(handle, request).await
    }

    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        fence: u64,
        request: &layer3_adapter::AgentOpenRequest,
        conversation: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        self.inner
            .reconnect_agent(handle, fence, request, conversation, updates)
            .await
    }

    async fn resources(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        self.inner.resources(handle).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}

pub(super) fn attach_mutation_faults<S: FixtureStore>(
    h: &mut Harness<S>,
    skills: Arc<dyn AgentSkillResolver>,
) -> Arc<MutationFaults> {
    let faults = MutationFaults::new(h.adapter.clone());
    h.adapter = faults.clone();
    let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
    config.lease_duration = Duration::from_secs(30);
    config.retry_delay = Duration::from_secs(1);
    config.open_timeout = Duration::from_secs(2);
    h.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: h.store.clone(),
            adapter: h.adapter.clone(),
            skills,
            registry: h.registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
        },
        config,
    );
    faults
}

fn scoped_skill_worker(
    harness: &Harness,
    skills: Arc<dyn AgentSkillResolver>,
    owner: Arc<layer2_core::agent_ownership::OwnershipCoordinator>,
    store: Arc<dyn layer2_core::sandbox::store::AgentLifecycleStore>,
    registry: Arc<LiveAgentRegistry>,
) -> Arc<AgentWorker> {
    let mut config = AgentWorkerConfig::new(owner.instance_id.clone(), DEPLOYMENT_ID)
        .with_ownership(Some(owner));
    config.lease_duration = Duration::from_secs(30);
    config.retry_delay = Duration::from_secs(1);
    config.open_timeout = Duration::from_secs(2);
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store,
            adapter: harness.adapter.clone(),
            skills,
            registry: registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(harness.store.clone(), registry),
        },
        config,
    );
    super::startup_scheduling_tests::install_memory_startup(&worker, harness.store.clone());
    worker
}

pub(super) fn install_scoped_skill_worker(
    harness: &mut Harness,
    skills: Arc<dyn AgentSkillResolver>,
    owner: Arc<layer2_core::agent_ownership::OwnershipCoordinator>,
    store: Arc<dyn layer2_core::sandbox::store::AgentLifecycleStore>,
) {
    harness.worker = scoped_skill_worker(harness, skills, owner, store, harness.registry.clone());
}

fn restart_scoped_skill_worker(
    harness: &Harness,
    skills: Arc<dyn AgentSkillResolver>,
    owner: Arc<layer2_core::agent_ownership::OwnershipCoordinator>,
) -> Arc<AgentWorker> {
    let registry = Arc::new(LiveAgentRegistry::default());
    registry.install_ownership(owner.clone());
    scoped_skill_worker(harness, skills, owner, harness.store.clone(), registry)
}

pub(super) fn attach_scoped_mutation_faults(
    harness: &mut Harness,
    skills: Arc<dyn AgentSkillResolver>,
    owner: Arc<layer2_core::agent_ownership::OwnershipCoordinator>,
) -> Arc<MutationFaults> {
    let faults = MutationFaults::new(harness.adapter.clone());
    harness.adapter = faults.clone();
    let store = harness.store.clone();
    install_scoped_skill_worker(harness, skills, owner, store);
    faults
}

fn restarted(harness: &Harness, skills: Arc<dyn AgentSkillResolver>) -> Arc<AgentWorker> {
    let registry = Arc::new(LiveAgentRegistry::default());
    let dependencies = AgentWorkerDependencies {
        store: harness.store.clone(),
        adapter: harness.adapter.clone(),
        skills,
        registry: registry.clone(),
        updates: harness.updates.clone(),
        operations: AgentOperationService::new(harness.store.clone(), registry),
    };
    let mut config = AgentWorkerConfig::new("restarted-worker", DEPLOYMENT_ID);
    config.lease_duration = Duration::from_secs(30);
    config.retry_delay = Duration::from_secs(1);
    config.open_timeout = Duration::from_secs(2);
    AgentWorker::new(dependencies, config)
}

pub(super) fn runtime_skill(version: &str, hash: char, locator: &str) -> AgentSkill {
    AgentSkill {
        id: "research".into(),
        name: None,
        version: Some(version.into()),
        archive_sha256: hash.to_string().repeat(64),
        source_url: format!("https://platform.example/{locator}"),
    }
}

#[path = "skill_material_tests/startup_material.rs"]
mod startup_material;

pub(super) async fn startup_fixture(
) -> super::first_message_contention_tests::scoped_startup::Fixture {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    super::first_message_contention_tests::scoped_startup::Fixture::new(
        mongodb::Client::with_uri_str(uri).await.unwrap(),
    )
    .await
}

pub(super) async fn replay_startup(worker: &AgentWorker, retrying: &Agent) {
    let due = mongodb::bson::DateTime::parse_rfc3339_str(&retrying.work.ready_at)
        .unwrap()
        .to_system_time();
    if let Ok(delay) = due.duration_since(SystemTime::now()) {
        assert!(delay <= Duration::from_secs(2));
        tokio::time::sleep(delay).await;
    }
    let now = SystemTime::now();
    assert!(worker.run_one(&retrying.id, now).await.unwrap());
    assert!(!worker.run_one(&retrying.id, now).await.unwrap());
}

pub(super) fn worker_with_skills(
    fixture: &super::first_message_contention_tests::scoped_startup::Fixture,
    skills: Arc<dyn AgentSkillResolver>,
) -> Arc<AgentWorker> {
    let config = AgentWorkerConfig::new(fixture.coordinator.instance_id.as_str(), DEPLOYMENT_ID);
    scoped_worker_with_config(fixture, skills, config)
}

/// The fixture coordinator has no heartbeat task. A short durable retry keeps
/// the real database due time within its membership lease.
pub(super) fn worker_with_skill_retry(
    fixture: &super::first_message_contention_tests::scoped_startup::Fixture,
    skills: Arc<dyn AgentSkillResolver>,
    retry_delay: Duration,
) -> Arc<AgentWorker> {
    let mut config =
        AgentWorkerConfig::new(fixture.coordinator.instance_id.as_str(), DEPLOYMENT_ID);
    config.retry_delay = retry_delay;
    scoped_worker_with_config(fixture, skills, config)
}

fn scoped_worker_with_config(
    fixture: &super::first_message_contention_tests::scoped_startup::Fixture,
    skills: Arc<dyn AgentSkillResolver>,
    config: AgentWorkerConfig,
) -> Arc<AgentWorker> {
    use crate::sandbox::agent_worker::support::effects::ScopedAgentOperations;

    let harness = &fixture.harness;
    let store = &harness.store;
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: harness.adapter.clone(),
            skills,
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(store.clone(), harness.registry.clone()),
        },
        config.with_ownership(Some(fixture.coordinator.clone())),
    );
    worker
        .install_scoped_operations(
            ScopedAgentOperations {
                controls: worker.mongo_controls(store.clone()),
                connections: worker.scoped_connections(store.clone()),
            },
            store.scoped_agent_startup_writes().unwrap(),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    worker
}

#[path = "skill_material_tests/live_retry.rs"]
mod live_retry;
use live_retry::exercise_live_skill_install_replays_pinned_material_after_lost_response;

pub(super) fn install_skill_key(agent: &Agent) -> layer2_core::operation_keys::DerivedOpKey {
    let origin = agent
        .work
        .live_skills
        .last()
        .unwrap()
        .origin
        .as_ref()
        .unwrap();
    layer2_core::operation_keys::DeterministicKeyTree::new(
        agent.id.as_str(),
        &origin.operation_id,
        origin.originating_fence,
    )
    .supervisor_operation_key("install_skill")
}

#[tokio::test]
async fn live_skill_resolution_failure_does_not_fail_the_agent_or_publish_installation() {
    use layer2_core::sandbox::AgentSkillInstallStatus;
    use layer2_core::{Authorization, Caller, Capability};
    let skills = ScriptedSkills::new([
        Ok(vec![]),
        Err(AgentSkillResolutionError::NotFound(
            "not owner accessible".into(),
        )),
    ]);
    let (harness, ownership, _) = Harness::with_scoped_startup(skills).await;
    let admitted = harness.admit("live-skill-denied", Vec::new()).await;
    ownership.set_parent(admitted.id.clone(), admitted.sandbox_id.clone());
    let ready = harness.drive_ready(&admitted.id).await;
    let caller = Caller::new(
        ready.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
    operations
        .install_skill(
            &caller,
            &ready.id,
            SkillRef {
                source: SkillSource::Ornn,
                id: SkillId::new("research"),
                version: Some("7.0".into()),
            },
        )
        .await
        .unwrap();
    harness.run(&ready.id, SystemTime::now()).await;
    let failed = harness.stored(&ready.id).await;
    assert_eq!(failed.status, AgentStatus::Ready);
    assert!(failed.work.is_settled());
    assert_eq!(
        failed.work.live_skills[0].status,
        AgentSkillInstallStatus::Failed
    );
    assert!(failed.work.live_skills[0].material.is_none());
    assert_eq!(failed.profile, ready.profile);
    assert!(harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .homes[&AgentSlot::new(ready.id.as_str())]
        .skills
        .is_empty());
}

#[path = "skill_upgrade_tests.rs"]
mod upgrade_tests;

#[path = "skill_parent_fence_tests/mod.rs"]
mod parent_fence;

#[path = "skill_resolution_contract_tests.rs"]
mod resolution_contract_tests;
