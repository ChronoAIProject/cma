use super::first_message_contention_tests::scoped_startup::StartupOnly;
use super::*;
use crate::sandbox::agent_worker::support::effects::{
    AgentOperationClaim, AgentPurgePlan, ScopedAgentConnections, ScopedAgentOperations,
};
use crate::sandbox::agent_worker::support::lifecycle_failure::{
    AgentStartupPersistence, StartupAttemptPersistence, StartupOpenMaterial,
};
use crate::sandbox::agent_worker::ConnectionSweep;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::agent_ownership::{OwnershipCoordinator, WorkScope};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompletePayload, OpenAgentSignInNotice,
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn replica<S: FixtureStore>(harness: &Harness<S>, parent: &Sandbox) -> Arc<dyn SandboxAdapter> {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = "registry.example/runtime:next".into();
    let adapter = CodexAdapter::with_backend(harness.backend.clone(), spec);
    Arc::new(super::skill_home::with_bound_home(
        adapter,
        parent
            .lifecycle
            .home
            .as_deref()
            .expect("the original bound home"),
    ))
}

fn replica_worker(
    harness: &Harness,
    adapter: Arc<dyn SandboxAdapter>,
    ownership: Arc<OwnershipCoordinator>,
) -> Arc<AgentWorker> {
    let registry = Arc::new(LiveAgentRegistry::default());
    registry.install_ownership(ownership.clone());
    AgentWorker::new(
        AgentWorkerDependencies {
            store: harness.store.clone(),
            adapter,
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: registry.clone(),
            updates: DurableAgentUpdateRecorder::new(harness.store.clone()),
            operations: AgentOperationService::new(harness.store.clone(), registry),
        },
        AgentWorkerConfig::new("another-replica", DEPLOYMENT_ID).with_ownership(Some(ownership)),
    )
}

struct RetryConnections;

#[async_trait::async_trait]
impl ScopedAgentConnections for RetryConnections {
    async fn reconcile_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        panic!("absent-runtime retry must not reconcile live connections")
    }

    async fn reconcile_slice_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
        _: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        panic!("absent-runtime retry must not reconcile live connections")
    }

    async fn attach_ready(
        &self,
        _: &AgentOperationClaim,
        _: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        panic!("absent-runtime retry must not publish Ready")
    }
}

struct RetryableMemoryStartup {
    store: Arc<InMemorySandboxStore>,
    pin_fault: Option<Arc<OpenPinFault>>,
}

#[derive(Debug, Clone, Copy)]
enum OpenPinFaultKind {
    StaleFence,
    Superseded,
    UnknownCommit,
}

struct OpenPinFault {
    kind: OpenPinFaultKind,
    calls: AtomicUsize,
}

impl AgentStartupPersistence for RetryableMemoryStartup {
    fn scope<'a>(
        &'a self,
        claim: &'a AgentStartupClaim,
        scope_is_current: &'a (dyn Fn() -> bool + Sync),
    ) -> Box<dyn StartupAttemptPersistence + 'a> {
        Box::new(RetryableMemoryAttempt {
            store: self.store.as_ref(),
            claim,
            scope_is_current,
            pin_fault: self.pin_fault.as_deref(),
        })
    }
}

struct RetryableMemoryAttempt<'a> {
    store: &'a InMemorySandboxStore,
    claim: &'a AgentStartupClaim,
    scope_is_current: &'a (dyn Fn() -> bool + Sync),
    pin_fault: Option<&'a OpenPinFault>,
}

#[async_trait::async_trait]
impl TimeoutPersistence for RetryableMemoryAttempt<'_> {
    type Error = SandboxStoreError;

    async fn refresh_incarnation(
        &self,
        context: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        Ok(Some(context.clone()))
    }

    async fn mark_fencing_rollback(
        &self,
        _: &OperationContext,
        _: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        panic!("absent-runtime retry must not roll back before deadline")
    }

    async fn schedule_retry(
        &self,
        context: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        if ready_at_ms > context.lease.deadline_at_ms {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent retry exceeds deadline",
            ));
        }
        let Some(mut agent) = self.store.get_agent(&self.claim.agent.id).await? else {
            return Ok(Confirmed::Superseded);
        };
        if agent.status != AgentStatus::Starting || agent.work.attempts != context.attempt {
            return Ok(Confirmed::Superseded);
        }
        let previous = agent.revision;
        let ready_ms = u64::try_from(ready_at_ms)
            .map_err(|_| SandboxStoreError::InvalidTransaction("Invalid Agent retry date"))?;
        agent.revision += 1;
        agent.work.ready_at = rfc3339_at(SystemTime::UNIX_EPOCH + Duration::from_millis(ready_ms));
        agent.work.attempts += 1;
        self.store.save_agent(previous, agent).await?;
        Ok(Confirmed::Applied(()))
    }
}

#[async_trait::async_trait]
impl StartupAttemptPersistence for RetryableMemoryAttempt<'_> {
    async fn server_time_ms(&self) -> Result<Option<i64>, SandboxStoreError> {
        let elapsed = SystemTime::UNIX_EPOCH.elapsed().unwrap();
        Ok(Some(i64::try_from(elapsed.as_millis()).unwrap()))
    }

    fn observe_startup_hold(&self, _: i64) {
        panic!("absent-runtime fixture must not observe a startup hold")
    }

    fn observe_startup_skill_failure(&self, _: crate::store::startup_open::StartupSkillFailure) {
        panic!("absent-runtime fixture must not observe a startup skill failure")
    }

    async fn publish_open_notice(
        &self,
        _: &OperationContext,
        _: OpenAgentSignInNotice,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        panic!("absent-runtime fixture must not publish sign-in notice")
    }

    async fn confirmed_rollback_lease(
        &self,
        _: &OperationContext,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        panic!("absent-runtime fixture must not admit rollback")
    }

    async fn open_material(&self) -> Result<Option<StartupOpenMaterial>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(None);
        }
        Ok(Some(StartupOpenMaterial {
            originating_fence: self.claim.lease.originating_fence(),
            payload: self.store.startup_open_payload(self.claim)?,
        }))
    }

    async fn pin_open_payload(
        &self,
        context: &OperationContext,
        payload: &OpenAgentCompletePayload,
        provenance: &MutationProvenance,
        _resolved_skills: Option<&[layer2_core::sandbox::ResolvedAgentSkill]>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        assert_eq!(context.lease, self.claim.lease);
        assert_eq!(
            provenance.originating_fence,
            self.claim.lease.originating_fence()
        );
        if let Some(fault) = self.pin_fault {
            fault.calls.fetch_add(1, Ordering::Relaxed);
            return match fault.kind {
                OpenPinFaultKind::StaleFence => Ok(Confirmed::StaleFence),
                OpenPinFaultKind::Superseded => Ok(Confirmed::Superseded),
                OpenPinFaultKind::UnknownCommit => Err(SandboxStoreError::Unavailable(
                    crate::store::agent_worker_transaction::startup_transaction::UNKNOWN_COMMIT
                        .into(),
                )),
            };
        }
        self.store.pin_startup_open(self.claim, payload)?;
        Ok(Confirmed::Applied(()))
    }

    fn observe_worktree_refusal(&self, _: crate::store::startup_open::StartupWorktreeRefusal) {
        unreachable!()
    }

    async fn read_worktree_refusal(
        &self,
        _: &OperationContext,
    ) -> Result<Option<crate::store::startup_open::StartupWorktreeRefusal>, SandboxStoreError> {
        Ok(None)
    }

    async fn reserve_purge(
        &self,
        _: &OperationContext,
    ) -> Result<Option<AgentPurgePlan>, SandboxStoreError> {
        panic!("absent-runtime fixture must not authorize purge")
    }

    async fn publish_failed(
        &self,
        _: &OperationContext,
        _: crate::store::startup_open::StartupRollbackProof,
        _: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        panic!("absent-runtime fixture must remain retryable")
    }
}

#[tokio::test]
async fn agent_startup_adopts_the_bound_replacement_generation_and_persisted_image() {
    let mut harness = Harness::with_store_services_home(
        Arc::new(InMemorySandboxStore::default()),
        Arc::new(EmptyAgentSkillResolver),
        4,
        None,
        true,
    )
    .await;
    harness.now = SystemTime::now();
    harness.backend.record_receiver_observations();
    let agent = harness.admit("replacement-runtime", Vec::new()).await;
    let now = SystemTime::now();
    let original_runtime = harness.adapter.runtime_inventory().await.unwrap();
    let (ownership, coordinator) = super::lifecycle_failure_tests::owner().await;
    ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    let parent = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let adapter = replica(&harness, &parent);
    let worker = replica_worker(&harness, adapter.clone(), coordinator);
    super::startup_scheduling_tests::install_memory_startup(&worker, harness.store.clone());
    assert!(Box::pin(worker.run_one(&agent.id, now)).await.unwrap());
    assert!(!Box::pin(worker.run_one(&agent.id, now)).await.unwrap());
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.operation_lease().is_none());
    assert_eq!(harness.backend.open_agent_complete_observations().len(), 1);
    let inventory = adapter.runtime_inventory().await.unwrap();
    assert_eq!(inventory, original_runtime);
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].generation, 4);
    assert_eq!(inventory[0].handle, harness.runtime);
}

#[tokio::test]
async fn absent_runtime_leaves_agent_startup_retryable_without_reprovisioning() {
    let mut harness = Harness::with_store_services_home(
        Arc::new(InMemorySandboxStore::default()),
        Arc::new(EmptyAgentSkillResolver),
        1,
        None,
        true,
    )
    .await;
    harness.now = SystemTime::now();
    harness.backend.record_receiver_observations();
    let agent = harness.admit("missing-runtime", Vec::new()).await;
    let admitted = harness
        .store
        .startup_lease_for_test(&agent.id)
        .expect("admitted startup lease");
    let parent = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let adapter = replica(&harness, &parent);
    let observed = crate::sandbox::runtime_attachment::adopt_bound_runtime(
        adapter.as_ref(),
        &parent,
        DEPLOYMENT_ID,
    )
    .await
    .unwrap();
    assert_eq!(observed, harness.runtime);
    adapter.teardown(&harness.runtime).await.unwrap();
    let (ownership, coordinator) = super::lifecycle_failure_tests::owner().await;
    ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    let worker = replica_worker(&harness, adapter.clone(), coordinator);
    worker
        .install_agent_persistence(
            ScopedAgentOperations {
                controls: Arc::new(StartupOnly),
                connections: Arc::new(RetryConnections),
            },
            Box::new(RetryableMemoryStartup {
                store: harness.store.clone(),
                pin_fault: None,
            }),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    assert!(Box::pin(worker.run_one(&agent.id, SystemTime::now()))
        .await
        .unwrap());
    let retry = harness.stored(&agent.id).await;
    assert_eq!(retry.status, AgentStatus::Starting);
    let lease = harness
        .store
        .startup_lease_for_test(&agent.id)
        .expect("startup remains admitted");
    assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(lease.op_id, admitted.op_id);
    assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(retry.work.attempts, agent.work.attempts + 1);
    assert!(retry.conversation.conversation_id.is_none());
    assert!(harness
        .backend
        .open_agent_complete_observations()
        .is_empty());
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
}

#[tokio::test]
async fn unconfirmed_startup_open_pin_never_reaches_the_provider() {
    use crate::store::agent_worker_transaction::startup_transaction::UNKNOWN_COMMIT;

    for kind in [
        OpenPinFaultKind::StaleFence,
        OpenPinFaultKind::Superseded,
        OpenPinFaultKind::UnknownCommit,
    ] {
        let mut harness = Harness::with_store_services_home(
            Arc::new(InMemorySandboxStore::default()),
            Arc::new(EmptyAgentSkillResolver),
            1,
            None,
            true,
        )
        .await;
        harness.now = SystemTime::now();
        harness.backend.record_receiver_observations();
        let agent = harness.admit("unconfirmed-open-pin", Vec::new()).await;
        let admitted = harness.store.startup_lease_for_test(&agent.id).unwrap();
        let parent = harness
            .store
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let (ownership, coordinator) = super::lifecycle_failure_tests::owner().await;
        ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
        let worker = replica_worker(&harness, replica(&harness, &parent), coordinator);
        let fault = Arc::new(OpenPinFault {
            kind,
            calls: AtomicUsize::new(0),
        });
        worker
            .install_agent_persistence(
                ScopedAgentOperations {
                    controls: Arc::new(StartupOnly),
                    connections: Arc::new(RetryConnections),
                },
                Box::new(RetryableMemoryStartup {
                    store: harness.store.clone(),
                    pin_fault: Some(fault.clone()),
                }),
                layer3_adapter::codex::CodexConfig::default(),
            )
            .unwrap();

        let result = Box::pin(worker.run_one(&agent.id, SystemTime::now())).await;
        match kind {
            OpenPinFaultKind::StaleFence | OpenPinFaultKind::Superseded => {
                assert_eq!(result, Ok(false), "{kind:?}");
            }
            OpenPinFaultKind::UnknownCommit => {
                assert_eq!(
                    result,
                    Err(SandboxStoreError::Unavailable(UNKNOWN_COMMIT.into()))
                );
            }
        }
        assert_eq!(fault.calls.load(Ordering::Relaxed), 1, "{kind:?}");
        assert!(harness.backend.open_agent_complete_observations().is_empty());
        let current = harness.stored(&agent.id).await;
        assert_eq!(current.status, AgentStatus::Starting);
        assert_eq!(current.work.attempts, agent.work.attempts);
        assert!(current.conversation.conversation_id.is_none());
        let lease = harness.store.startup_lease_for_test(&agent.id).unwrap();
        assert_eq!(lease.op_id, admitted.op_id);
        assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
        assert_eq!(lease.phase, OpExecPhase::Executing);
    }
}

#[tokio::test]
async fn foreign_parent_is_rejected_before_runtime_adoption() {
    let (harness, ownership, _) =
        Harness::with_scoped_startup(Arc::new(EmptyAgentSkillResolver)).await;
    let admitted = harness.admit("foreign-parent", Vec::new()).await;
    let agent = harness.stored(&admitted.id).await;
    ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    let mut workspace = harness
        .store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let revision = workspace.revision;
    workspace.owner = SubjectId::new("foreign-owner");
    workspace.revision += 1;
    harness
        .store
        .save_workspace(revision, workspace.clone())
        .await
        .unwrap();

    // Leave the bound runtime unavailable so the test distinguishes rejected
    // lineage at claim time from a retry after native inspection.
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let requests = harness.backend.requests().await.len();
    let lease = harness.store.startup_lease_for_test(&agent.id).unwrap();
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap();
    let logs = harness.store.agent_log(&agent.id, 0, 100).await.unwrap();
    let events = harness
        .store
        .sandbox_events(&agent.sandbox_id, 0, 100)
        .await
        .unwrap();
    assert!(
        !Box::pin(harness.worker.run_one(&agent.id, SystemTime::now()))
            .await
            .unwrap()
    );
    assert_eq!(harness.store.startup_lease_for_test(&agent.id), Some(lease));
    assert_eq!(harness.stored(&agent.id).await, agent);
    assert_eq!(
        harness
            .store
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap(),
        Some(workspace)
    );
    assert_eq!(
        harness
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap(),
        worktree
    );
    assert_eq!(
        harness.store.agent_log(&agent.id, 0, 100).await.unwrap(),
        logs
    );
    assert_eq!(
        harness
            .store
            .sandbox_events(&agent.sandbox_id, 0, 100)
            .await
            .unwrap(),
        events
    );
    assert_eq!(harness.backend.requests().await.len(), requests);
}

#[tokio::test]
async fn workspace_preparation_uses_the_exact_bound_replacement_runtime() {
    let harness = Harness::with_store_services_home(
        Arc::new(InMemorySandboxStore::default()),
        Arc::new(EmptyAgentSkillResolver),
        4,
        None,
        true,
    )
    .await;
    let now = SystemTime::now();
    let mut workspace = harness.workspace.clone();
    workspace.id = WorkspaceId::generate();
    workspace.name = "second".into();
    workspace.path = "/home/cma/second".into();
    workspace.profile.content.name = "second".into();
    workspace.profile.content.location = WorkspaceLocation::Directory {
        name: "second".into(),
    };
    workspace.profile.digest =
        layer2_core::profiles::content_digest(&workspace.profile.content).unwrap();
    workspace.resolved_commit = None;
    workspace.ready_at = None;
    workspace.status = WorkspaceStatus::Preparing;
    workspace.work = WorkspaceWorkState::new(rfc3339_at(now));
    harness
        .store
        .create_workspace(workspace.clone())
        .await
        .unwrap();
    let parent = harness
        .store
        .get_sandbox(&workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let adapter = replica(&harness, &parent);
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: harness.store.clone(),
            adapter: adapter.clone(),
        },
        WorkspaceWorkerConfig::new("another-replica", DEPLOYMENT_ID),
    );
    let ready = worker
        .run_until_ready(&workspace.id, now)
        .await
        .unwrap()
        .workspace;
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    let inventory = adapter.runtime_inventory().await.unwrap();
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].generation, 4);
    assert_eq!(inventory[0].handle, harness.runtime);
}
