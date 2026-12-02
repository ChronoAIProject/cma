use super::*;
use layer2_core::agent_ownership::OwnershipCoordinator;

use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};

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
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn absent_runtime_leaves_agent_startup_retryable_without_reprovisioning() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = Fixture::new(mongodb::Client::with_uri_str(&uri).await.unwrap()).await;
    let agent = fixture.admit("missing-runtime", None).await;
    let admitted = fixture.admitted_lease(&agent.id).await;
    let h = &fixture.harness;
    let parent = h
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let replica = replica(h, &parent);
    let observed = crate::sandbox::runtime_attachment::adopt_bound_runtime(
        replica.as_ref(),
        &parent,
        DEPLOYMENT_ID,
    )
    .await
    .unwrap();
    assert_eq!(observed, h.runtime);
    h.adapter.teardown(&h.runtime).await.unwrap();
    assert_eq!(
        fixture.run_startup(&agent.id).await,
        ScheduleOutcome::Completed
    );
    let retry = fixture.stored(&agent.id).await;
    let lease = fixture.admitted_lease(&agent.id).await;
    assert_eq!(retry.status, AgentStatus::Starting);
    assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(lease.op_id, admitted.op_id);
    assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(retry.work.attempts, agent.work.attempts + 1);
    assert!(retry.conversation.conversation_id.is_none());
    assert_eq!(fixture.open_calls(), 0);
    assert!(fixture.wake.is_empty());
    assert!(replica.runtime_inventory().await.unwrap().is_empty());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
async fn foreign_parent_is_rejected_before_runtime_adoption() {
    let (harness, ownership, _) =
        Harness::with_scoped_startup(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("foreign-parent", Vec::new()).await;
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

    // Unavailable runtime inspection would retry. Invalid lineage must
    // terminalize startup before the worker contacts the runtime.
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let requests = harness.backend.requests().await.len();
    Box::pin(harness.worker.run_one(&agent.id, SystemTime::now()))
        .await
        .unwrap();
    let rejected = harness.stored(&agent.id).await;
    assert_eq!(rejected.status, AgentStatus::Failed);
    assert_eq!(rejected.failure.unwrap().class, "agent_lineage_invalid");
    assert!(rejected.work.receipts.is_empty());
    assert_eq!(
        harness
            .store
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap(),
        Some(workspace)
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
