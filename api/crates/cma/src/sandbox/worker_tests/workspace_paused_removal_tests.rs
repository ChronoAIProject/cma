use super::harness::fenced_mongo::{Fixture as MongoFixture, LeaseTiming};
use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use crate::store::MongoSandboxStore;
use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
};
use layer2_core::sandbox::store::{
    AgentStore as _, SandboxTransaction, SandboxTransactionStore as _,
    WorkspaceAdmissionStore as _, WorkspaceStore as _, WorkspaceWorkerStore as _,
    WorktreeStore as _,
};
use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentStatus, AgentWorkState, ConversationState, CreateInlineWorkspace,
    InlineWorkspaceSource, ProvisioningExecution, SandboxHome, SandboxHomeRecovery, TypedFailure,
    Workspace, WorkspaceService, WorkspaceServiceError, WorkspaceStatus, Worktree, WorktreeStatus,
};
use layer2_core::{AgentId, AgentProfileId, WorkspaceId, WorktreeId};
use layer3_adapter::wire::v4::RemoveWorkspaceRequest;
use layer3_adapter::HomeVolumeStore as _;
use mongodb::bson::{self, doc, Document};

const RETRY_DELAY: Duration = Duration::from_secs(5);

pub(super) struct Fixture {
    pub(super) mongo: MongoFixture,
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) service: Arc<WorkspaceService>,
    pub(super) backend: InMemoryHostedBackend,
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    parent_id: SandboxId,
    pub(super) owner: Caller,
    removals: Arc<Mutex<Vec<RemoveWorkspaceRequest>>>,
}

impl Fixture {
    pub(super) async fn new(with_runtime: bool) -> Self {
        let mongo = MongoFixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
        let store = Arc::new(mongo.store.clone());
        store.install_sandbox_admission_routing_fixture().unwrap();
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let (parent, adapter) = if with_runtime {
            let mut parent = harness.create().await;
            let homes = home_tests::Homes::new(&harness);
            let adapter = home_tests::adapter(&harness, homes.clone());
            let mut home = SandboxHome::reserve(&parent.id, home_tests::home_policy()).unwrap();
            home.request.scope = homes.allocation_scope();
            parent.lifecycle.home = Some(Box::new(home.clone()));
            let revision = parent.revision;
            parent.revision += 1;
            harness
                .store
                .save_sandbox(revision, parent.clone())
                .await
                .unwrap();
            home.bind(homes.prepare(&home.request).await.unwrap())
                .unwrap();
            parent.lifecycle.home = Some(Box::new(home));
            let revision = parent.revision;
            parent.revision += 1;
            harness
                .store
                .save_sandbox(revision, parent.clone())
                .await
                .unwrap();

            let now = SystemTime::now();
            let material = harness.credentials.issue(&parent, 1, now).await.unwrap();
            parent.credential.current = Some(material.authority.clone());
            let execution = ProvisioningExecution::default();
            parent.runtime = Some(
                SandboxWorker::bootstrap_fixture_runtime(
                    adapter.as_ref(),
                    &mut parent,
                    material,
                    execution,
                    rfc3339_at(now),
                )
                .await,
            );
            parent.lifecycle.runtime_generation_high_water = 1;
            parent.credential.key_generation = 1;
            parent.credential.delivered = true;
            parent.status = SandboxStatus::Active;
            parent.work = SandboxWorkState::settled(rfc3339_at(now));
            parent.work.execution = Some(execution);
            parent.revision = 1;
            parent.hydrate_operation_lease(None);
            (parent, adapter)
        } else {
            (
                MongoSandboxStore::retained_pause_fixture_sandbox(),
                harness.adapter,
            )
        };
        store.create_sandbox(parent.clone()).await.unwrap();
        // Numbered Sandbox creation normally supplies the Workspace routing key.
        let routed = mongo.rows.update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str()))}},
        ).await.unwrap();
        assert_eq!(routed.matched_count, 1);
        let owner = caller(parent.owner.as_str(), [Capability::UseOwnSandboxes]);
        let service =
            WorkspaceService::new(store.clone(), Arc::new(InMemoryProfileStore::default()));
        Self {
            mongo,
            store,
            service,
            backend: harness.backend,
            adapter,
            parent_id: parent.id,
            owner,
            removals: Arc::default(),
        }
    }

    pub(super) fn worker(&self, holder: &str) -> Arc<WorkspaceWorker> {
        let mut config = WorkspaceWorkerConfig::new(holder, "test")
            .with_execution(ProvisioningExecution::default())
            .with_replicas(true)
            .with_prepare_observations(true);
        config.retry_delay = RETRY_DELAY;
        WorkspaceWorker::new_recording_removals(
            WorkspaceWorkerDependencies {
                store: self.store.clone(),
                adapter: self.adapter.clone(),
            },
            config,
            self.removals.clone(),
        )
    }

    pub(super) async fn create(&self, name: &str) -> Result<Workspace, WorkspaceServiceError> {
        self.service
            .create_inline(
                &self.owner,
                &self.parent_id,
                CreateInlineWorkspace {
                    source: InlineWorkspaceSource::Empty,
                    name: Some(name.into()),
                },
            )
            .await
    }

    async fn create_ready(&self, name: &str) -> Workspace {
        let workspace = self.create(name).await.unwrap();
        let ready = self
            .worker("prepare-worker")
            .run_until_ready(&workspace.id, SystemTime::now())
            .await
            .unwrap()
            .workspace;
        assert_eq!(ready.status, WorkspaceStatus::Ready);
        ready
    }

    async fn seed_ready(&self, name: &str) -> Workspace {
        let mut workspace = self.create(name).await.unwrap();
        let revision = workspace.revision;
        workspace.record_resolved_commit("a".repeat(40)).unwrap();
        let at = rfc3339_at(SystemTime::now());
        workspace.work.reset_schedule(at.clone());
        workspace
            .transition(WorkspaceStatus::Ready, at, None)
            .unwrap();
        self.store
            .save_workspace(revision, workspace.clone())
            .await
            .unwrap();
        workspace
    }

    pub(super) async fn parent(&self) -> Sandbox {
        self.store
            .get_sandbox(&self.parent_id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn stored_workspace(&self, id: &WorkspaceId) -> Workspace {
        self.store.get_workspace(id).await.unwrap().unwrap()
    }

    async fn workspace_row(&self, id: &WorkspaceId) -> Document {
        self.mongo
            .client
            .database(&self.mongo.rows.namespace().db)
            .collection::<Document>("workspaces")
            .find_one(doc! {"_id": id.as_str()})
            .await
            .unwrap()
            .unwrap()
    }

    async fn removal_lease(&self, id: &WorkspaceId) -> ActiveOpLease {
        let row = self.workspace_row(id).await;
        let lease: ActiveOpLease =
            bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone()).unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::RemoveWorkspace);
        lease
    }

    async fn events(&self) -> Vec<layer2_core::sandbox::SandboxEvent> {
        self.store
            .sandbox_events(&self.parent_id, 0, 100)
            .await
            .unwrap()
    }

    async fn remove(&self, id: &WorkspaceId) -> Result<Workspace, WorkspaceServiceError> {
        self.service.remove(&self.owner, id).await
    }
}

fn assert_removal_pending(workspace: &Workspace) {
    assert_eq!(workspace.status, WorkspaceStatus::Removing);
    assert!(!workspace.work_is_settled());
    assert!(workspace.work.lease.is_none());
    assert!(workspace.removed_at.is_none());
    assert!(workspace.failed.is_none());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pause_following_removal_admission_fails_durably_reserves_name_and_recovers_after_resume() {
    let f = Fixture::new(true).await;
    let alpha = f.create_ready("alpha").await;
    let sibling = f.create_ready("sibling").await;
    let historical = f.create_ready("historical-removal").await;
    let mut historical = f.remove(&historical.id).await.unwrap();
    assert_removal_pending(&historical);
    let removing = f.remove(&alpha.id).await.unwrap();
    assert_removal_pending(&removing);
    let original = f.removal_lease(&alpha.id).await;
    assert_eq!(original.op_fence, original.originating_fence());

    // Seed a historical Paused parent without a numbered Pause fence.
    let active = f.parent().await;
    let mut paused = active.clone();
    paused.status = SandboxStatus::Paused;
    paused.lifecycle.suspended_runtime = paused.runtime.take().map(Box::new);
    paused.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: paused
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap(),
        source_generation: paused.lifecycle.runtime_generation_high_water,
        resume_pause: None,
    }));
    paused.revision += 1;
    f.store
        .save_sandbox(active.revision, paused.clone())
        .await
        .unwrap();
    let paused = f.parent().await;
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.workspace_offline_pause_fence(), None);

    // Persist the predecessor's terminal record and event as a historical
    // fixture. The numbered admission above follows the pending replay path.
    let historical_failure = TypedFailure {
        class: Workspace::REMOVAL_SANDBOX_PAUSED_CLASS.into(),
        detail: Workspace::PAUSED_REMOVAL_RECOVERY.into(),
    };
    let at = rfc3339_at(SystemTime::now());
    let revision = historical.revision;
    historical.work.reset_schedule(at.clone());
    historical
        .transition(
            WorkspaceStatus::Failed,
            at.clone(),
            Some(historical_failure.clone()),
        )
        .unwrap();
    f.store
        .commit(SandboxTransaction::SaveWorkspaceAndAppend {
            repository_runtime: None,
            expected_revision: revision,
            workspace: Box::new(historical.clone()),
            event_at: at,
            event: SandboxEventKind::WorkspaceFailed {
                workspace_id: historical.id.clone(),
                failure: historical_failure.clone(),
            },
        })
        .await
        .unwrap();
    let retired_claim = f
        .mongo
        .client
        .database(&f.mongo.rows.namespace().db)
        .collection::<Document>("workspaces")
        .update_one(
            doc! {"_id": historical.id.as_str()},
            doc! {"$unset": {"op_lease": "", "workspace_removal_victims": ""}},
        )
        .await
        .unwrap();
    assert_eq!(retired_claim.modified_count, 1);
    let failed = f.stored_workspace(&historical.id).await;
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    assert!(failed.work_is_settled());
    assert!(failed.work.lease.is_none());
    assert!(failed.removed_at.is_none());
    assert_eq!(failed.failed, Some(historical_failure.clone()));
    assert_eq!(
        f.remove(&historical.id).await,
        Err(WorkspaceServiceError::RemovalSandboxPaused)
    );
    assert_eq!(
        f.create("historical-removal").await,
        Err(WorkspaceServiceError::NameConflict)
    );

    let worker = f.worker("remove-worker");
    let run_at = SystemTime::now();
    let events = f.events().await;
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                &event.kind,
                SandboxEventKind::WorkspaceFailed { workspace_id, failure }
                    if workspace_id == &historical.id && failure == &historical_failure
            ))
            .count(),
        1
    );
    let later = run_at + Duration::from_secs(3_600);
    assert!(!f
        .store
        .due_workspace_work(&rfc3339_at(later), 50)
        .await
        .unwrap()
        .contains(&historical.id));
    assert!(!worker.run_one(&historical.id, later).await.unwrap());
    assert!(worker.run_one(&alpha.id, run_at).await.unwrap());
    let pending = f.stored_workspace(&alpha.id).await;
    assert_removal_pending(&pending);
    assert_eq!(pending.work.attempts, 1);
    let fence = f.removal_lease(&alpha.id).await;
    assert_eq!(fence.op_id, original.op_id);
    assert_eq!(fence.originating_fence(), original.originating_fence());
    assert_eq!(fence.deadline_at_ms, original.deadline_at_ms);
    let row = f.workspace_row(&alpha.id).await;
    assert_eq!(f.remove(&alpha.id).await, Ok(pending.clone()));
    assert!(!worker.run_one(&alpha.id, run_at).await.unwrap());
    assert!(!f
        .store
        .due_workspace_work(&rfc3339_at(run_at), 50)
        .await
        .unwrap()
        .contains(&alpha.id));
    assert_eq!(f.workspace_row(&alpha.id).await, row);
    assert_eq!(f.events().await, events);
    assert_eq!(f.parent().await, paused);
    assert_eq!(f.stored_workspace(&sibling.id).await, sibling);
    assert!(f.removals.lock().unwrap().is_empty());

    assert_eq!(
        f.create("alpha").await,
        Err(WorkspaceServiceError::NameConflict)
    );
    let error = f.remove(&sibling.id).await.unwrap_err();
    assert_eq!(error, WorkspaceServiceError::RemovalSandboxPaused);
    assert_eq!(error.to_string(), Workspace::PAUSED_REMOVAL_RECOVERY);
    assert_eq!(f.stored_workspace(&sibling.id).await, sibling);
    assert_eq!(f.parent().await, paused);

    // Restore the original runtime binding as the input from completed Resume.
    let mut resumed = paused.clone();
    resumed.status = SandboxStatus::Active;
    resumed.runtime = resumed
        .lifecycle
        .suspended_runtime
        .take()
        .map(|runtime| *runtime);
    resumed.lifecycle.home_recovery = None;
    resumed.revision += 1;
    f.store
        .save_sandbox(paused.revision, resumed)
        .await
        .unwrap();
    assert_eq!(f.parent().await.status, SandboxStatus::Active);
    assert_eq!(
        f.create("alpha").await,
        Err(WorkspaceServiceError::NameConflict)
    );
    assert_eq!(f.remove(&alpha.id).await, Ok(pending));
    assert_eq!(
        f.create(&historical.name).await,
        Err(WorkspaceServiceError::NameConflict)
    );
    let readmitted = f.remove(&historical.id).await.unwrap();
    assert_eq!(readmitted.id, historical.id);
    assert_eq!(readmitted.revision, historical.revision + 1);
    assert_removal_pending(&readmitted);
    assert_eq!(f.remove(&historical.id).await, Ok(readmitted));
    let historical_lease = f.removal_lease(&historical.id).await;
    assert!(worker
        .run_one(&historical.id, SystemTime::now())
        .await
        .unwrap());
    let expiry = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(fence.lease_until_ms).unwrap());
    let eligible_at = expiry.max(run_at + RETRY_DELAY);
    // The numbered claim uses Mongo's clock and outlives the retry backoff.
    if let Ok(wait) = eligible_at.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait + Duration::from_millis(100)).await;
    }
    assert!(worker.run_one(&alpha.id, SystemTime::now()).await.unwrap());

    let events = f.events().await;
    for (workspace, lease) in [(&alpha, &original), (&historical, &historical_lease)] {
        let removed = f.stored_workspace(&workspace.id).await;
        assert_eq!(removed.status, WorkspaceStatus::Removed);
        assert!(removed.work_is_settled());
        assert!(removed.removed_at.is_some());
        assert!(removed.failed.is_none());
        assert_eq!(f.remove(&workspace.id).await, Ok(removed));
        assert_eq!(events.iter().filter(|event| matches!(
            &event.kind, SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &workspace.id
        )).count(), 1);
        {
            let removals = f.removals.lock().unwrap();
            let requests = removals
                .iter()
                .filter(|request| request.request.workspace_id == workspace.id.as_str())
                .collect::<Vec<_>>();
            let [request] = requests.as_slice() else {
                panic!("expected one physical removal for {}", workspace.id);
            };
            assert_eq!(request.request.name, workspace.name);
            assert_eq!(
                request.provenance.as_ref().unwrap().originating_fence,
                lease.originating_fence()
            );
        }
        let recreated = f.create(&workspace.name).await.unwrap();
        assert_eq!(recreated.name, workspace.name);
        assert_ne!(recreated.id, workspace.id);
    }
    assert_eq!(f.removals.lock().unwrap().len(), 2);
    assert_eq!(f.stored_workspace(&sibling.id).await, sibling);
    f.mongo.drop_database().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pausing_defers_removal_without_mutating_agents_until_parent_settles_paused() {
    let f = Fixture::new(false).await;
    let target = f.seed_ready("with-child").await;
    let control = f.seed_ready("empty-control").await;
    let worktree_id = WorktreeId::generate();
    let agent_id = AgentId::generate();
    let stamp = rfc3339_at(SystemTime::now());
    f.store
        .create_worktree(Worktree {
            id: worktree_id.clone(),
            workspace_id: target.id.clone(),
            sandbox_id: f.parent_id.clone(),
            owner: target.owner.clone(),
            name: "wt-child".into(),
            path: format!("{}/.worktrees/wt-child", target.path),
            branch: format!("cma/{agent_id}"),
            base_commit: target.resolved_commit.clone().unwrap(),
            status: WorktreeStatus::Ready,
            agent_id: Some(agent_id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
    f.store
        .create_agent(Agent {
            id: agent_id.clone(),
            worktree_id: worktree_id.clone(),
            workspace_id: target.id.clone(),
            sandbox_id: f.parent_id.clone(),
            owner: target.owner.clone(),
            origin: AgentOrigin::Manual,
            creation_key: "paused-child".into(),
            creation_fingerprint: "d".repeat(64),
            profile: AgentProfileSnapshot {
                id: AgentProfileId("agp_paused_child".into()),
                revision: 1,
                digest: "a".repeat(64),
                content: AgentProfileContent {
                    isolated_agent: false,
                    model: None,
                    thinking_effort: ThinkingEffort::Medium,
                    permission_level: PermissionLevel::Guarded,
                    skills: vec![],
                    system_prompt: String::new(),
                },
            },
            capabilities: Default::default(),
            title: None,
            status: AgentStatus::Paused,
            requested_stop_reason: None,
            stop_reason: None,
            conversation: ConversationState {
                turn_timeout: None,
                preferences: Default::default(),
                managed_guidance_revision: 0,
                observations: Default::default(),
                settings: None,
                conversation_id: None,
                runtime_generation: None,
                last_seq: 0,
                first_message: None,
                active_turn: None,
                operation: None,
                queued_messages: vec![],
            },
            work: AgentWorkState::settled(stamp.clone()),
            failure: None,
            created_at: stamp.clone(),
            ready_at: Some(stamp.clone()),
            updated_at: stamp,
            stopped_at: None,
            deleted_at: None,
            revision: 1,
        })
        .await
        .unwrap();

    let child = f.store.get_agent(&agent_id).await.unwrap().unwrap();
    let tree = f.store.get_worktree(&worktree_id).await.unwrap().unwrap();
    assert_eq!(child.requested_stop_reason, None);
    assert_removal_pending(&f.remove(&target.id).await.unwrap());
    assert_removal_pending(&f.remove(&control.id).await.unwrap());
    let original = f.removal_lease(&target.id).await;

    let parent = f.parent().await;
    let at = rfc3339_at(SystemTime::now());
    f.store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            f.parent_id.clone(),
            parent.owner,
            at.clone(),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(f.parent().await.status, SandboxStatus::Pausing);
    let context = f
        .store
        .read_admitted_sandbox_operation(
            &f.parent_id,
            layer2_core::sandbox_shard_id(f.parent_id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context.lease.op_kind, MajorOpKind::PauseSandbox);

    let worker = f.worker("pausing-worker");
    assert!(worker.run_one(&target.id, SystemTime::now()).await.unwrap());
    let deferred = f.stored_workspace(&target.id).await;
    assert_removal_pending(&deferred);
    assert_eq!(deferred.work.attempts, 1);
    assert_eq!(
        f.store.get_agent(&agent_id).await.unwrap(),
        Some(child.clone())
    );
    assert_eq!(
        f.store.get_worktree(&worktree_id).await.unwrap(),
        Some(tree.clone())
    );
    assert!(f.removals.lock().unwrap().is_empty());

    let publication = f
        .store
        .publish_retained_pause(&context, &"b".repeat(64), |current| {
            let mut paused = current.clone();
            paused
                .complete_lifecycle_runtime_suspension(
                    &context.lease.owner_member,
                    context.lease.op_fence,
                    at.clone(),
                )
                .unwrap();
            Ok(paused)
        })
        .await
        .unwrap();
    assert_eq!(publication, Confirmed::Applied(()));
    let paused = f.parent().await;
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(
        paused.workspace_offline_pause_fence(),
        Some(context.lease.op_fence)
    );

    let row = f.workspace_row(&target.id).await;
    let events = f.events().await;
    // The linked checkout lacks original Open evidence. Refusal rolls back
    // the offline cascade and leaves the numbered Workspace admission pending.
    assert_eq!(
        f.store
            .begin_workspace_removal(&target.id, &target.owner, rfc3339_at(SystemTime::now()))
            .await,
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(f.stored_workspace(&target.id).await, deferred);
    assert_eq!(f.workspace_row(&target.id).await, row);
    let lease = f.removal_lease(&target.id).await;
    assert_eq!(lease.op_id, original.op_id);
    assert_eq!(lease.originating_fence(), original.originating_fence());
    assert_eq!(lease.deadline_at_ms, original.deadline_at_ms);
    assert_eq!(f.store.get_agent(&agent_id).await.unwrap(), Some(child));
    assert_eq!(
        f.store.get_worktree(&worktree_id).await.unwrap(),
        Some(tree)
    );
    assert_eq!(f.events().await, events);
    assert_eq!(f.parent().await, paused);

    let removed = f.remove(&control.id).await.unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert!(removed.work_is_settled());
    assert!(removed.removed_at.is_some());
    assert_eq!(f.remove(&control.id).await, Ok(removed));
    assert_eq!(f.workspace_row(&target.id).await, row);
    assert!(f.removals.lock().unwrap().is_empty());
    f.mongo.drop_database().await;
}
