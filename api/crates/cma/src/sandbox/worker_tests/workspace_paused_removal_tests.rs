use super::*;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
};
use layer2_core::sandbox::store::{
    AgentStore as _, WorkAuthorityProtocol, WorkspaceAdmissionStore as _, WorkspaceStore as _,
    WorkspaceWorkerStore as _, WorktreeStore as _,
};
use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentStatus, AgentWorkState, AgentWorkStep, ConversationState,
    CreateInlineWorkspace, InlineWorkspaceSource, ProvisioningExecution, TypedFailure, Workspace,
    WorkspaceService, WorkspaceServiceError, WorkspaceStatus, WorkspaceWorkStep, Worktree,
    WorktreeStatus,
};
use layer2_core::{AgentId, AgentProfileId, WorkspaceId, WorktreeId};

struct Fixture {
    harness: Harness,
    service: Arc<WorkspaceService>,
    parent_id: SandboxId,
    now: SystemTime,
}

impl Fixture {
    async fn new() -> Self {
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let created = harness.create().await;
        let now = start_time(&created) + Duration::from_secs(60);
        harness.drive_active(&created.id, now).await;
        let service = WorkspaceService::new(
            harness.store.clone(),
            Arc::new(InMemoryProfileStore::default()),
        );
        Self {
            harness,
            service,
            parent_id: created.id,
            now,
        }
    }

    fn worker(&self, holder: &str) -> Arc<WorkspaceWorker> {
        WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: self.harness.store.clone(),
                adapter: self.harness.adapter.clone(),
            },
            WorkspaceWorkerConfig::new(holder, "test")
                .with_execution(ProvisioningExecution::default())
                .with_replicas(true)
                .with_prepare_observations(true),
        )
    }

    async fn create_ready(&self, name: &str) -> Workspace {
        let mut ws = self
            .service
            .create_inline(
                &caller("owner", [Capability::UseOwnSandboxes]),
                &self.parent_id,
                CreateInlineWorkspace {
                    source: InlineWorkspaceSource::Empty,
                    name: Some(name.into()),
                },
            )
            .await
            .unwrap();
        let rev = ws.revision;
        ws.work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
        ws.work.ready_at = rfc3339_at(self.now);
        ws.revision += 1;
        self.harness
            .store
            .save_workspace(rev, ws.clone())
            .await
            .unwrap();
        let drained = self
            .worker("prepare-worker")
            .run_until_ready(&ws.id, self.now)
            .await
            .unwrap();
        assert_eq!(drained.workspace.status, WorkspaceStatus::Ready);
        drained.workspace
    }

    async fn stored_workspace(&self, id: &WorkspaceId) -> Workspace {
        self.harness.store.get_workspace(id).await.unwrap().unwrap()
    }

    async fn drive_status(&self, target: SandboxStatus, mut now: SystemTime) -> Sandbox {
        for _ in 0..32 {
            let current = self.harness.stored(&self.parent_id).await;
            if current.status == target {
                return current;
            }
            if !self
                .harness
                .worker
                .run_one(&self.parent_id, now)
                .await
                .unwrap()
            {
                now += Duration::from_secs(10);
            }
        }
        panic!(
            "sandbox did not reach {target:?}; got {:?}",
            self.harness.stored(&self.parent_id).await.status
        );
    }

    async fn pause_parent(&self, now: SystemTime) -> Sandbox {
        self.harness
            .store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                self.parent_id.clone(),
                SubjectId::new("owner"),
                rfc3339_at(now),
                None,
            ))
            .await
            .unwrap();
        self.drive_status(SandboxStatus::Paused, now).await
    }

    async fn resume_parent(&self, now: SystemTime) -> Sandbox {
        self.harness
            .store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
                self.parent_id.clone(),
                SubjectId::new("owner"),
                rfc3339_at(now),
                SandboxReviveCause::ExplicitRequest,
            ))
            .await
            .unwrap();
        self.drive_status(SandboxStatus::Active, now).await
    }
}

#[tokio::test]
async fn pause_following_removal_admission_fails_durably_reserves_name_and_recovers_after_resume() {
    let f = Fixture::new().await;
    let alpha = f.create_ready("alpha").await;
    let sibling = f.create_ready("sibling").await;
    let owner = caller("owner", [Capability::UseOwnSandboxes]);

    // Admit deletion while parent is Active, then pause parent before worker executes removal.
    let removing = f.service.remove(&owner, &alpha.id).await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let paused_at = f.now + Duration::from_secs(5);
    let paused_parent = f.pause_parent(paused_at).await;
    assert_eq!(paused_parent.status, SandboxStatus::Paused);
    let remove_rpcs_before = f
        .harness
        .backend
        .requests()
        .await
        .iter()
        .filter(|(_, frame)| matches!(frame, RequestFrame::RemoveWorkspace(_)))
        .count();

    let worker = f.worker("remove-worker");
    let run_at = paused_at + Duration::from_secs(5);
    assert!(worker.run_one(&alpha.id, run_at).await.unwrap());

    // Durable failure recorded with the exact recovery action; no indefinite pending work.
    let failed = f.stored_workspace(&alpha.id).await;
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    assert_eq!(failed.work.step, WorkspaceWorkStep::None);
    assert!(failed.work.lease.is_none());
    assert!(failed.removed_at.is_none());
    assert_eq!(
        failed.failed,
        Some(TypedFailure {
            class: Workspace::REMOVAL_SANDBOX_PAUSED_CLASS.into(),
            detail: Workspace::PAUSED_REMOVAL_RECOVERY.into(),
        })
    );
    let events = f
        .harness
        .store
        .sandbox_events(&f.parent_id, 0, 100)
        .await
        .unwrap();
    assert!(events.iter().any(|event| {
        matches!(
            &event.kind,
            SandboxEventKind::WorkspaceFailed {
                workspace_id,
                failure,
            } if workspace_id == &alpha.id
                && failure.class == Workspace::REMOVAL_SANDBOX_PAUSED_CLASS
                && failure.detail == Workspace::PAUSED_REMOVAL_RECOVERY
        )
    }));

    // Parent Sandbox stays Paused (never implicitly resumed), sibling stays Ready, queue is quiet.
    assert_eq!(
        f.harness.stored(&f.parent_id).await.status,
        SandboxStatus::Paused
    );
    assert_eq!(f.stored_workspace(&sibling.id).await, sibling);
    let later = run_at + Duration::from_secs(3600);
    assert!(f
        .harness
        .store
        .due_workspace_work(&rfc3339_at(later), 50)
        .await
        .unwrap()
        .is_empty());
    assert!(!worker.run_one(&alpha.id, later).await.unwrap());
    assert_eq!(
        f.harness
            .backend
            .requests()
            .await
            .iter()
            .filter(|(_, frame)| matches!(frame, RequestFrame::RemoveWorkspace(_)))
            .count(),
        remove_rpcs_before
    );

    // Name stays reserved while Failed & Paused, and retrying Delete workspace is refused with guidance.
    assert_eq!(
        f.service
            .create_inline(
                &owner,
                &f.parent_id,
                CreateInlineWorkspace {
                    source: InlineWorkspaceSource::Empty,
                    name: Some("alpha".into()),
                },
            )
            .await,
        Err(WorkspaceServiceError::NameConflict)
    );
    assert_eq!(
        f.harness.stored(&f.parent_id).await.status,
        SandboxStatus::Paused
    );
    assert_eq!(
        f.service.remove(&owner, &alpha.id).await,
        Err(WorkspaceServiceError::RemovalSandboxPaused)
    );

    // Resume parent to Active: name is STILL reserved until cleanup actually succeeds.
    let resumed_at = run_at + Duration::from_secs(20);
    let active_parent = f.resume_parent(resumed_at).await;
    assert_eq!(active_parent.status, SandboxStatus::Active);
    assert_eq!(
        f.service
            .create_inline(
                &owner,
                &f.parent_id,
                CreateInlineWorkspace {
                    source: InlineWorkspaceSource::Empty,
                    name: Some("alpha".into()),
                },
            )
            .await,
        Err(WorkspaceServiceError::NameConflict)
    );

    // Retry Delete workspace after resume -> re-admits Removing -> removes on active Runtime -> Removed.
    let readmitted = f.service.remove(&owner, &alpha.id).await.unwrap();
    assert_eq!(readmitted.status, WorkspaceStatus::Removing);
    assert!(readmitted.failed.is_none());
    let finish_at = resumed_at + Duration::from_secs(10);
    assert!(worker.run_one(&alpha.id, finish_at).await.unwrap());
    let removed = f.stored_workspace(&alpha.id).await;
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert_eq!(removed.work.step, WorkspaceWorkStep::None);
    assert!(removed.removed_at.is_some());
    assert!(removed.failed.is_none());
    assert_eq!(f.stored_workspace(&sibling.id).await, sibling);
    assert_eq!(
        f.harness
            .backend
            .requests()
            .await
            .iter()
            .filter(|(_, frame)| matches!(frame, RequestFrame::RemoveWorkspace(_)))
            .count(),
        remove_rpcs_before + 1
    );

    // Only after Removed is the Workspace name slot released.
    let recreated = f
        .service
        .create_inline(
            &owner,
            &f.parent_id,
            CreateInlineWorkspace {
                source: InlineWorkspaceSource::Empty,
                name: Some("alpha".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(recreated.name, "alpha");
    assert_ne!(recreated.id, alpha.id);
}

#[tokio::test]
async fn pausing_defers_removal_without_mutating_agents_until_parent_settles_paused() {
    let f = Fixture::new().await;
    let target = f.create_ready("with-child").await;
    let worktree_id = WorktreeId::generate();
    let agent_id = AgentId::generate();
    let stamp = rfc3339_at(f.now);
    f.harness
        .store
        .create_worktree(Worktree {
            id: worktree_id.clone(),
            workspace_id: target.id.clone(),
            sandbox_id: f.parent_id.clone(),
            owner: SubjectId::new("owner"),
            name: "wt-child".into(),
            path: format!("{}/.worktrees/{}", target.path, agent_id),
            branch: format!("cma/{agent_id}"),
            base_commit: target.resolved_commit.clone().unwrap(),
            status: WorktreeStatus::Ready,
            agent_id: Some(agent_id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
    f.harness
        .store
        .create_agent(Agent {
            id: agent_id.clone(),
            worktree_id,
            workspace_id: target.id.clone(),
            sandbox_id: f.parent_id.clone(),
            owner: SubjectId::new("owner"),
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
            work: AgentWorkState::new(AgentWorkStep::None, stamp.clone()),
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

    f.harness
        .store
        .begin_workspace_removal(&target.id, &target.owner, rfc3339_at(f.now))
        .await
        .unwrap();

    // Parent enters Pausing: worker defers without scheduling stray Agent stops.
    let mut parent = f.harness.stored(&f.parent_id).await;
    let rev = parent.revision;
    parent.status = SandboxStatus::Pausing;
    parent.revision += 1;
    f.harness.store.save_sandbox(rev, parent).await.unwrap();

    let worker = f.worker("pausing-worker");
    assert!(worker.run_one(&target.id, f.now).await.unwrap());
    let deferred = f.stored_workspace(&target.id).await;
    assert_eq!(deferred.status, WorkspaceStatus::Removing);
    assert_eq!(deferred.work.attempts, 1);
    assert!(deferred.failed.is_none());
    assert_eq!(
        f.harness
            .store
            .get_agent(&agent_id)
            .await
            .unwrap()
            .unwrap()
            .requested_stop_reason,
        None
    );

    // Once parent settles to Paused: worker fails durably without touching the paused child Agent.
    let mut parent = f.harness.stored(&f.parent_id).await;
    let rev = parent.revision;
    parent.status = SandboxStatus::Paused;
    parent.runtime = None;
    parent.revision += 1;
    f.harness.store.save_sandbox(rev, parent).await.unwrap();

    let settled_at = f.now + Duration::from_secs(31);
    assert!(worker.run_one(&target.id, settled_at).await.unwrap());
    let failed = f.stored_workspace(&target.id).await;
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    assert_eq!(failed.work.step, WorkspaceWorkStep::None);
    assert!(failed.removed_at.is_none());
    assert_eq!(
        failed.failed,
        Some(TypedFailure {
            class: Workspace::REMOVAL_SANDBOX_PAUSED_CLASS.into(),
            detail: Workspace::PAUSED_REMOVAL_RECOVERY.into(),
        })
    );
    assert_eq!(
        f.harness
            .store
            .get_agent(&agent_id)
            .await
            .unwrap()
            .unwrap()
            .requested_stop_reason,
        None
    );
}
