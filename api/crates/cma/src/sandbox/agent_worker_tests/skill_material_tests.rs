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

#[tokio::test]
async fn selected_material_survives_failure_stop_and_delete_without_resolution() {
    for rejected in [false, true] {
        let skills = ScriptedSkills::new([Ok(vec![runtime_skill("7.0", 'a', "archive")])]);
        let (mut harness, placement, coordinator) =
            Harness::with_scoped_startup(skills.clone()).await;
        let faults =
            attach_scoped_mutation_faults(&mut harness, skills.clone(), coordinator.clone());
        let agent = harness
            .admit(
                "material-cleanup",
                vec![SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("research"),
                    version: None,
                }],
            )
            .await;
        placement.set_parent(agent.id.clone(), agent.sandbox_id.clone());
        let terminal = if rejected {
            faults.refuse_open(AdapterError::Rejected("home was not created".into()));
            harness.run(&agent.id, harness.now).await;
            let failed = harness.stored(&agent.id).await;
            assert_eq!(failed.status, AgentStatus::Failed);
            failed
        } else {
            let ready = harness.drive_ready(&agent.id).await;
            harness
                .store
                .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
                    target: AgentControlTarget::from(&ready),
                    reason: AgentStopReason::Owner,
                    requested_at: rfc3339_at(harness.now + Duration::from_secs(5)),
                })
                .await
                .unwrap();
            for _ in 0..3 {
                assert!(harness
                    .worker
                    .run_one(&agent.id, harness.now + Duration::from_secs(5))
                    .await
                    .unwrap());
            }
            let stopped = harness.stored(&agent.id).await;
            assert_eq!(stopped.status, AgentStatus::Stopped);
            assert_eq!(stopped.work.resolved_skills, ready.work.resolved_skills);
            stopped
        };
        assert_eq!(
            terminal.work.resolved_skills.as_ref().unwrap()[0].version,
            "7.0"
        );
        harness
            .store
            .schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&terminal),
                requested_at: rfc3339_at(harness.now + Duration::from_secs(10)),
            })
            .await
            .unwrap();
        for _ in 0..4 {
            assert!(harness
                .worker
                .run_one(&agent.id, harness.now + Duration::from_secs(10))
                .await
                .unwrap());
        }
        let deleted = harness.stored(&agent.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert_eq!(deleted.work.resolved_skills, terminal.work.resolved_skills);
        assert_eq!(deleted.profile, agent.profile);
        assert_eq!(skills.calls.load(Ordering::Relaxed), 1);
    }
}

#[tokio::test]
async fn restarted_home_reuses_material_when_alias_changes_or_metadata_disappears() {
    for unavailable in [false, true] {
        let first = runtime_skill("7.0", 'a', "original");
        let original = ScriptedSkills::new([Ok(vec![first.clone()])]);
        let mut harness = Harness::with_upgrade_support(original.clone()).await;
        harness.backend.record_receiver_observations();
        let (placement, coordinator) = super::lifecycle_failure_tests::owner().await;
        harness.registry.install_ownership(coordinator.clone());
        harness.now = SystemTime::now();
        let faults =
            attach_scoped_mutation_faults(&mut harness, original.clone(), coordinator.clone());
        let agent = harness
            .admit(
                "restart-material",
                vec![SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("research"),
                    version: Some("@stable".into()),
                }],
            )
            .await;
        placement.set_parent(agent.id.clone(), agent.sandbox_id.clone());
        faults.lose_open_receipt();
        harness.run(&agent.id, harness.now).await;
        let retrying = harness.stored(&agent.id).await;
        let initial = harness.backend.open_agent_complete_observations();
        assert_eq!(initial.len(), 1);
        assert!(retrying.conversation.conversation_id.is_none());
        assert_eq!(
            retrying.work.resolved_skills.as_ref().unwrap()[0].version,
            "7.0"
        );
        assert_eq!(original.calls.load(Ordering::Relaxed), 1);

        let result = if unavailable {
            Err(AgentSkillResolutionError::Unavailable(
                "metadata service is offline".into(),
            ))
        } else {
            Ok(vec![runtime_skill(
                "9.0",
                'b',
                "latest-now-points-elsewhere",
            )])
        };
        let replacement = ScriptedSkills::new([result]);
        *replacement.locators.lock().unwrap() =
            VecDeque::from([vec!["https://new-platform.example/current-download".into()]]);
        let worker = restart_scoped_skill_worker(&harness, replacement.clone(), coordinator);
        let retry_at = harness.now + Duration::from_secs(2);
        assert!(worker.run_one(&agent.id, retry_at).await.unwrap());
        assert!(!worker.run_one(&agent.id, retry_at).await.unwrap());
        let ready = harness.stored(&agent.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        assert_eq!(ready.work.resolved_skills, retrying.work.resolved_skills);
        assert_eq!(ready.profile, agent.profile);
        assert_eq!(replacement.calls.load(Ordering::Relaxed), 0);
        let opens = harness.backend.open_agent_complete_observations();
        assert_eq!(opens.len(), 2);
        let first_open = &initial[0].request;
        let replay = &opens[1].request;
        assert_eq!(replay.request.rt_op_id, first_open.request.rt_op_id);
        assert_eq!(
            layer2_core::profiles::content_digest(&replay.request).unwrap(),
            layer2_core::profiles::content_digest(&first_open.request).unwrap()
        );
        assert_eq!(
            replay.provenance.as_ref().unwrap().originating_fence,
            first_open.provenance.as_ref().unwrap().originating_fence
        );
        let receipt = &opens[1]
            .response
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .receipt;
        assert_eq!(
            ready.conversation.conversation_id,
            Some(receipt.conversation_id.to_string())
        );
        let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert_eq!(
            snapshot.homes[&AgentSlot::new(agent.id.to_string())].skills,
            [first]
        );
    }
}

#[tokio::test]
async fn empty_skill_selection_is_committed_once_across_a_lost_reply_and_restart() {
    let original = ScriptedSkills::new([Ok(vec![])]);
    let (mut harness, placement, coordinator) =
        Harness::with_scoped_startup(original.clone()).await;
    let faults = attach_scoped_mutation_faults(&mut harness, original.clone(), coordinator.clone());
    let agent = harness.admit("restart-empty", vec![]).await;
    placement.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    assert_eq!(agent.work.resolved_skills, None);
    faults.lose_open_receipt();
    harness.run(&agent.id, harness.now).await;
    assert_eq!(
        harness.stored(&agent.id).await.work.resolved_skills,
        Some(vec![])
    );
    let replacement = ScriptedSkills::new([Err(AgentSkillResolutionError::Unavailable(
        "must not resolve".into(),
    ))]);
    replacement.locators.lock().unwrap().push_back(vec![]);
    let worker = restart_scoped_skill_worker(&harness, replacement.clone(), coordinator);
    let retry_at = harness.now + Duration::from_secs(2);
    assert!(worker.run_one(&agent.id, retry_at).await.unwrap());
    assert!(!worker.run_one(&agent.id, retry_at).await.unwrap());
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.work.resolved_skills, Some(vec![]));
    assert_eq!(original.calls.load(Ordering::Relaxed), 1);
    assert_eq!(replacement.calls.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn legacy_home_evidence_without_material_fails_closed_before_resolution_or_effects() {
    for completed in [false, true] {
        let skills = ScriptedSkills::new([]);
        let (harness, placement, _) = Harness::with_scoped_startup(skills.clone()).await;
        let agent = harness.admit("legacy-home", vec![]).await;
        placement.set_parent(agent.id.clone(), agent.sandbox_id.clone());
        let mut legacy = harness.stored(&agent.id).await;
        let revision = legacy.revision;
        // Historical storage format for a split home effect with no skill material.
        let mut evidence = serde_json::json!({
            "step": "materialize_home",
            "operation_id": format!("agent:{}:home:create:v1", agent.id),
            "request_sha256": "c".repeat(64),
        });
        if completed {
            evidence["completed_at"] = serde_json::json!(rfc3339_at(harness.now));
            legacy
                .work
                .receipts
                .push(serde_json::from_value(evidence).unwrap());
        } else {
            legacy
                .work
                .cleanup_debt
                .push(serde_json::from_value(evidence).unwrap());
        }
        legacy.revision += 1;
        harness
            .store
            .save_agent(revision, legacy.clone())
            .await
            .unwrap();
        harness.run(&agent.id, harness.now).await;
        let failed = harness.stored(&agent.id).await;
        assert_eq!(failed.status, AgentStatus::Failed);
        assert_eq!(
            failed.failure.as_ref().unwrap().class,
            "agent_skill_material_missing"
        );
        assert_eq!(failed.work.resolved_skills, None);
        assert_eq!(failed.work.cleanup_debt, legacy.work.cleanup_debt);
        assert_eq!(failed.work.receipts, legacy.work.receipts);
        assert_eq!(skills.calls.load(Ordering::Relaxed), 0);
        assert!(harness
            .backend
            .snapshot(&harness.runtime)
            .await
            .unwrap()
            .homes
            .is_empty());
    }
}

#[tokio::test]
async fn invalid_resolved_material_and_runtime_locators_never_create_home_intent() {
    for case in 0..5 {
        let mut material = runtime_skill("7.0", 'a', "archive");
        match case {
            0 => material.id = "different".into(),
            1 => material.version = Some("@stable".into()),
            2 => material.archive_sha256 = "A".repeat(64),
            3 => material.source_url = "http://platform.example/archive".into(),
            _ => material.source_url = "https://user@platform.example/archive".into(),
        }
        let skills = ScriptedSkills::new([Ok(vec![material])]);
        let (harness, placement, _) = Harness::with_scoped_startup(skills.clone()).await;
        let agent = harness
            .admit(
                "invalid-material",
                vec![SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("research"),
                    version: None,
                }],
            )
            .await;
        placement.set_parent(agent.id.clone(), agent.sandbox_id.clone());
        harness.run(&agent.id, harness.now).await;
        let failed = harness.stored(&agent.id).await;
        assert_eq!(failed.status, AgentStatus::Failed);
        assert_eq!(
            failed.failure.as_ref().unwrap().class,
            "agent_skill_invalid"
        );
        assert_eq!(failed.work.resolved_skills, None);
        assert!(failed.work.cleanup_debt.is_empty());
        assert!(harness
            .backend
            .snapshot(&harness.runtime)
            .await
            .unwrap()
            .homes
            .is_empty());
    }
}

pub(super) fn worker_with_skills(
    fixture: &super::first_message_contention_tests::scoped_startup::Fixture,
    skills: Arc<dyn AgentSkillResolver>,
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
        AgentWorkerConfig::new(fixture.coordinator.instance_id.as_str(), DEPLOYMENT_ID)
            .with_ownership(Some(fixture.coordinator.clone())),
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

async fn exercise_live_skill_install_replays_pinned_material_after_lost_response() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use layer2_core::sandbox::AgentSkillInstallStatus;
    use layer2_core::{Authorization, Caller, Capability};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = Fixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await;
    let harness = &fixture.harness;
    let original_skill = runtime_skill("7.0", 'a', "archive");
    let skills = ScriptedSkills::new([Ok(vec![original_skill.clone()])]);
    let admitted = harness.admit("live-skill", Vec::new()).await;
    fixture.run_startup(&admitted.id).await;
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let caller = Caller::new(
        ready.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
    let admitted_skill = operations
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
    let key = install_skill_key(&admitted_skill);
    harness.backend.record_install_skill_requests();
    harness
        .backend
        .lose_next_lifecycle_response(&harness.runtime, key.as_str());
    assert!(worker_with_skills(&fixture, skills.clone())
        .run_one(&ready.id, SystemTime::now())
        .await
        .unwrap());
    let pending = harness.stored(&ready.id).await;
    assert_eq!(install_skill_key(&pending), key);
    assert_eq!(
        pending.work.live_skills[0].status,
        AgentSkillInstallStatus::Pending
    );
    assert_eq!(
        pending.work.live_skills[0]
            .material
            .as_ref()
            .unwrap()
            .version,
        "7.0"
    );
    assert_eq!(skills.calls.load(Ordering::Relaxed), 1);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(
        snapshot.homes[&AgentSlot::new(ready.id.as_str())].skills,
        vec![original_skill.clone()]
    );

    let unavailable = ScriptedSkills::new([Err(AgentSkillResolutionError::Unavailable(
        "catalog down".into(),
    ))]);
    *unavailable.locators.lock().unwrap() =
        VecDeque::from([vec![original_skill.source_url.clone()]]);
    let worker = worker_with_skills(&fixture, unavailable.clone());
    let target = Harness::target(&ready);
    let authority = fixture.authority(&ready).await;
    harness.registry.detach_owner(&authority.token);
    assert!(!harness.registry.published_target_is_attached(&target));
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(harness.registry.published_target_is_attached(&target));
    let resumed = harness.stored(&ready.id).await;
    assert_eq!(
        resumed.work.live_skills[0].status,
        AgentSkillInstallStatus::Pending
    );
    assert_eq!(install_skill_key(&resumed), key);
    assert_eq!(
        resumed.work.live_skills[0].material,
        pending.work.live_skills[0].material
    );
    assert_eq!(
        resumed.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    let retry_at = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&resumed.work.ready_at).unwrap());
    assert!(worker
        .run_one(&ready.id, retry_at.max(SystemTime::now()))
        .await
        .unwrap());
    let installed = harness.stored(&ready.id).await;
    let requests = harness.backend.install_skill_requests();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|(runtime, request)| {
        runtime == &harness.runtime && request.request.rt_op_id == key.as_str()
    }));
    assert_eq!(requests[0].1.request.install, requests[1].1.request.install);
    assert!(installed.work.is_settled());
    assert_eq!(
        installed.work.live_skills[0].status,
        AgentSkillInstallStatus::Installed
    );
    assert_eq!(
        installed.work.live_skills[0].material,
        pending.work.live_skills[0].material
    );
    assert_eq!(installed.profile, ready.profile);
    assert_eq!(installed.work.resolved_skills, ready.work.resolved_skills);
    assert_eq!(installed.work.receipts, ready.work.receipts);
    assert_eq!(unavailable.calls.load(Ordering::Relaxed), 0);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(
        snapshot.homes[&AgentSlot::new(ready.id.as_str())].skills,
        vec![original_skill]
    );
    fixture.database.drop().await.unwrap();
}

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
