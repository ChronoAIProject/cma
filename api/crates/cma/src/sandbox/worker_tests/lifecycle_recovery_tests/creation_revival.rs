use super::*;
use crate::sandbox::agent_skills::AgentSkillResolver;
use crate::sandbox::agent_skills::EmptyAgentSkillResolver;
use crate::sandbox::agent_worker::support::effects::ScopedAgentOperations;
use crate::sandbox::agent_worker::support::lifecycle_failure::AgentStartupWrites;
use crate::sandbox::agent_worker::{AgentWorker, AgentWorkerConfig, AgentWorkerDependencies};
use crate::sandbox::worker_tests::native_suspension_tests::{
    runtime_image as native_fixture_image, FencedNativeFixture,
};
use crate::store::agent_log_segments::startup_failure::MongoAgentStartupCustody;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION};
use layer2_core::profiles::{WorkspaceProfileContent, WorkspaceProfileSnapshot};
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionStore, AgentControlStore, AgentControlTarget, AgentStopRequest,
    WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceAdmissionStore, WorkspaceStore,
};
use layer2_core::sandbox::{
    AgentOrigin, FirstMessageDelivery, Workspace, WorkspaceOrigin, WorkspaceSource,
    WorkspaceStatus, WorkspaceWorkState,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn paused_create_survives_each_revive_restart_and_starts_after_checkpoint_agents() {
    // Heap-pin the multi-generation fixture to fit the default test-thread stack.
    Box::pin(paused_create_scenario()).await;
}

async fn paused_create_scenario() {
    let mut fixture = FencedNativeFixture::new_with_commands(vec!["install-once".into()]).await;
    fixture.runtime_observations().record_credential_requests();
    let created = fixture.create().await;
    let now = start_time(&created);
    let image = native_fixture_image();
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let previous = fixture.prepare_agent(&active, now, 1).await;
    let workspace = fixture
        .store
        .get_workspace(&previous.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let paused = fixture.pause(&active).await;
    assert_eq!(paused.status, SandboxStatus::Paused);
    let revive_at = SystemTime::now();
    let request = AgentAdmission {
        binding: None,
        created_by: None,
        owner: active.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: layer2_core::AgentId::generate(),
        worktree_id: layer2_core::WorktreeId::generate(),
        profile: previous.profile.clone(),
        capabilities: previous.capabilities.clone(),
        title: None,
        first_message: Some(
            FirstMessageRecord::new(
                "paused-create",
                "Inspect the restored project",
                rfc3339_at(revive_at),
            )
            .unwrap(),
        ),
        origin: AgentOrigin::Manual,
        creation_key: "paused-create".into(),
        event_at: rfc3339_at(revive_at),
    };
    let new_agent = fixture
        .store
        .admit_agent(request.clone())
        .await
        .unwrap()
        .creation()
        .agent
        .clone();
    let mut cancelled_request = request.clone();
    cancelled_request.agent_id = layer2_core::AgentId::generate();
    cancelled_request.worktree_id = layer2_core::WorktreeId::generate();
    cancelled_request.creation_key = "cancelled-paused-create".into();
    cancelled_request.first_message = None;
    let cancelled = fixture
        .store
        .admit_agent(cancelled_request)
        .await
        .unwrap()
        .creation()
        .agent
        .clone();
    let reviving = fixture.stored(&active.id).await;
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    let stopped = fixture
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&cancelled),
            reason: layer2_core::sandbox::AgentStopReason::Owner,
            requested_at: rfc3339_at(revive_at),
        })
        .await
        .unwrap();
    assert!(matches!(
        stopped,
        layer2_core::sandbox::store::AgentControlResult::Scheduled(_)
    ));
    let stopping = stopped.agent();
    assert_eq!(stopping.status, AgentStatus::Stopping);
    let lease = stopping.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    assert!(lease.op_fence > cancelled.operation_lease().unwrap().op_fence);
    assert_eq!(fixture.stored(&active.id).await, reviving);
    assert_eq!(
        fixture.store.get_agent(&new_agent.id).await.unwrap(),
        Some(new_agent.clone())
    );
    let agent_worker =
        retained_agent_worker(&fixture, &image, Arc::new(EmptyAgentSkillResolver)).await;
    agent_worker
        .run_one(&new_agent.id, revive_at)
        .await
        .unwrap();
    for _ in 0..2 {
        agent_worker
            .run_one(&cancelled.id, revive_at)
            .await
            .unwrap();
    }
    assert_eq!(
        fixture
            .store
            .get_agent(&cancelled.id)
            .await
            .unwrap()
            .as_ref(),
        Some(stopping)
    );
    assert_eq!(fixture.stored(&active.id).await, reviving);
    assert!(fixture
        .store
        .get_agent(&new_agent.id)
        .await
        .unwrap()
        .unwrap()
        .work
        .cleanup_debt
        .is_empty());
    for _ in 0..8 {
        let current = fixture.stored(&active.id).await;
        let replay = fixture.store.admit_agent(request.clone()).await.unwrap();
        assert_eq!(replay.creation().agent.id, new_agent.id);
        if current.status == SandboxStatus::Active {
            break;
        }
        let waiting = fixture
            .store
            .get_agent(&new_agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(waiting.status, AgentStatus::Starting);
        assert!(!waiting
            .work
            .receipts
            .iter()
            .any(|receipt| receipt.effect == AgentEffect::AddWorktree));
        fixture
            .worker(&image)
            .run_one(&active.id, SystemTime::now())
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let revived = fixture.stored(&active.id).await;
    assert_eq!(revived.status, SandboxStatus::Active);
    let restored_previous = fixture
        .store
        .get_agent(&previous.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restored_previous.status, AgentStatus::Ready);
    assert_eq!(
        restored_previous.conversation.conversation_id,
        previous.conversation.conversation_id
    );
    let waiting = fixture
        .store
        .get_agent(&new_agent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(waiting.status, AgentStatus::Starting);
    assert_eq!(
        waiting.operation_lease().unwrap().op_kind,
        MajorOpKind::StartAgent
    );
    assert!(!waiting
        .work
        .receipts
        .iter()
        .any(|receipt| receipt.effect == AgentEffect::AddWorktree));
    assert!(waiting.conversation.conversation_id.is_none());
    for _ in 0..3 {
        agent_worker
            .run_one(&cancelled.id, SystemTime::now())
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(
        fixture
            .store
            .get_agent(&cancelled.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Stopped
    );
    for _ in 0..12 {
        agent_worker
            .run_one(&new_agent.id, SystemTime::now())
            .await
            .unwrap();
        let observed = fixture
            .store
            .get_agent(&new_agent.id)
            .await
            .unwrap()
            .unwrap();
        if observed
            .conversation
            .first_message
            .as_ref()
            .is_some_and(|message| message.state == FirstMessageDelivery::WriteConfirmed)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let started = fixture
        .store
        .get_agent(&new_agent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(started.status, AgentStatus::Working);
    assert!(started
        .operation_lease()
        .is_none_or(|lease| lease.op_kind != MajorOpKind::StartAgent));
    assert!(started.work.cleanup_debt.is_empty());
    let message = started.conversation.first_message.as_ref().unwrap();
    assert_eq!(message.state, FirstMessageDelivery::WriteConfirmed);
    assert_eq!(message.attempt, 1);
    assert_eq!(
        fixture
            .store
            .agent_log(&new_agent.id, 0, 100)
            .await
            .unwrap()
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
    let bootstraps = fixture.runtime_observations().bootstrap_requests();
    assert_eq!(bootstraps.len(), 1);
    assert_eq!(bootstraps[0].1.request.install.commands, ["install-once"]);
    fixture.finish().await;
}

pub(super) const RETAINED_AGENT_MEMBER: &str = "retained-agent-fixture";

pub(super) async fn retained_agent_worker(
    fixture: &FencedNativeFixture,
    image: &str,
    skills: Arc<dyn AgentSkillResolver>,
) -> Arc<AgentWorker> {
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
        .with_ownership(Some(coordinator))
        .with_parent_readiness(store.agent_parent_ready.clone());
    config.retry_delay = Duration::from_secs(1);
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: fixture.adapter(image),
            skills,
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
            registry,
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
                Arc::new(MongoAgentStartupCustody::new(store)),
                ownership,
            ),
            CodexConfig::default(),
        )
        .unwrap();
    worker
}

pub(super) fn workspace_for(agent: &Agent, now: SystemTime) -> Workspace {
    let content = WorkspaceProfileContent {
        location: WorkspaceLocation::Directory {
            name: "project-1".into(),
        },
        name: "project-1".into(),
        setup_commands: Vec::new(),
        agent_profiles: Vec::new(),
    };
    Workspace {
        id: agent.workspace_id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        owner: agent.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId::generate(),
            revision: 1,
            digest: layer2_core::profiles::content_digest(&content).unwrap(),
            content,
        },
        name: "project-1".into(),
        path: "/home/cma/project-1".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(rfc3339_at(now)),
        next_worktree_number: 2,
        created_at: rfc3339_at(now),
        ready_at: Some(rfc3339_at(now)),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn paused_workspace_create_restores_before_prepare_and_setup() {
    Box::pin(paused_workspace_create_scenario()).await;
}

async fn paused_workspace_create_scenario() {
    use layer3_adapter::hosted::HostedMutation;
    use mongodb::bson::{doc, Document};

    use crate::sandbox::workspace_worker::{
        WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
    };

    let fixture = FencedNativeFixture::new_with_commands(vec!["install-once".into()]).await;
    let backend = fixture.runtime_observations();
    backend.record_credential_requests();
    let created = fixture.create().await;
    let now = start_time(&created);
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &native_fixture_image())
        .await;
    backend.record_workspace_recovery_requests();
    let paused = fixture.pause(&active).await;
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(backend.workspace_recovery_requests().is_empty());
    let revive_at = SystemTime::now();
    let template = lifecycle_queue_tests::ready_agent(&active, now);
    let mut workspace = workspace_for(&template, revive_at);
    workspace.status = WorkspaceStatus::Preparing;
    workspace.resolved_commit = None;
    workspace.ready_at = None;
    workspace.work = WorkspaceWorkState::new(rfc3339_at(revive_at));
    workspace.profile.content.setup_commands = vec!["mkdir -p local".into()];
    workspace.profile.digest =
        layer2_core::profiles::content_digest(&workspace.profile.content).unwrap();
    fixture
        .store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: workspace.clone(),
            kind: WorkspaceAdmissionKind::Manual,
            event_at: rfc3339_at(revive_at),
        })
        .await
        .unwrap();
    let mut config = WorkspaceWorkerConfig::new("new-workspace-worker", "test");
    config.retry_delay = Duration::from_secs(1);
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: fixture.store.clone(),
            adapter: fixture.adapter(&native_fixture_image()),
        },
        config,
    );
    worker.run_one(&workspace.id, revive_at).await.unwrap();
    assert!(backend.workspace_recovery_requests().is_empty());
    let revived = fixture
        .drive(&active.id, SandboxStatus::Active, &native_fixture_image())
        .await;
    assert_eq!(revived.status, SandboxStatus::Active);
    let requests = backend.workspace_recovery_requests();
    assert!(matches!(
        requests.as_slice(),
        [(_, HostedMutation::RestoreAndReopen(_))]
    ));
    let workspaces = fixture.database().collection::<Document>("workspaces");
    for _ in 0..8 {
        let pending = fixture
            .store
            .get_workspace(&workspace.id)
            .await
            .unwrap()
            .unwrap();
        if pending.status == WorkspaceStatus::Ready {
            break;
        }
        let row = workspaces
            .find_one(doc! {"_id": workspace.id.as_str(), "revision": i64::try_from(pending.revision).unwrap()})
            .projection(doc! {"op_lease.lease_until_ms": 1})
            .await
            .unwrap()
            .unwrap();
        let lease = row.get_document("op_lease").unwrap();
        let lease_due = SystemTime::UNIX_EPOCH
            + Duration::from_millis(
                u64::try_from(lease.get_i64("lease_until_ms").unwrap()).unwrap(),
            );
        let due = stamp_time(&pending.work.ready_at).max(lease_due);
        tokio::time::sleep(due.duration_since(SystemTime::now()).unwrap_or_default()).await;
        let prepare_at = SystemTime::now();
        worker.run_one(&workspace.id, prepare_at).await.unwrap();
    }
    assert_eq!(
        fixture
            .store
            .get_workspace(&workspace.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Ready
    );
    let requests = backend.workspace_recovery_requests();
    let [(restore_handle, HostedMutation::RestoreAndReopen(restored)), (prepare_handle, HostedMutation::InitializeWorkspace(initialized))] =
        requests.as_slice()
    else {
        panic!("expected retained restore followed by one Workspace initialization");
    };
    let receiver = &initialized.provenance.as_ref().unwrap().runtime;
    let runtime = revived.runtime.as_ref().unwrap();
    assert_eq!(restore_handle, prepare_handle);
    assert_eq!(prepare_handle.0, runtime.runtime_id);
    assert_eq!(&restored.provenance.as_ref().unwrap().runtime, receiver);
    assert_eq!(receiver.sandbox_id, active.id.as_str());
    assert_eq!(Some(receiver.generation), runtime.provision_generation);
    assert_eq!(Some(&receiver.boot_id), runtime.boot_id.as_ref());
    assert_eq!(
        initialized.request.workspace.workspace_id,
        workspace.id.as_str()
    );
    assert_eq!(initialized.request.setup.commands, ["mkdir -p local"]);
    let bootstraps = backend.bootstrap_requests();
    assert_eq!(bootstraps.len(), 1);
    assert_eq!(bootstraps[0].1.request.install.commands, ["install-once"]);
    fixture.finish().await;
}
