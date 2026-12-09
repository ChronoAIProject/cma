use super::*;
use crate::sandbox::agent_worker_tests::startup_scheduling_tests::install_memory_startup;
use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, DuePage, OwnershipCoordinator, ScopedCandidate,
    ScopedCursor, WorkScope,
};
use layer2_core::sandbox::store::*;
use layer2_core::sandbox::{AgentLogEntry, Worktree};
use layer2_core::{Authorization, Caller, Capability};
use std::collections::BTreeSet;

struct ScopedPublicationStore(Arc<PublicationStore>);

macro_rules! forward_scoped {
    ($trait:ident { $(fn $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)* }) => {
        #[async_trait::async_trait]
        impl $trait for ScopedPublicationStore {
            $(async fn $name(&self, $($arg: $ty),*) -> $ret {
                self.0.$name($($arg),*).await
            })*
        }
    };
}

forward_scoped!(SandboxStore {
    fn create_sandbox(sandbox: Sandbox) -> Result<(), SandboxStoreError>;
    fn get_sandbox(id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError>;
    fn save_sandbox(expected_revision: u64, sandbox: Sandbox) -> Result<(), SandboxStoreError>;
    fn list_sandboxes(owner: &SubjectId, page: &PageRequest) -> Result<Page<Sandbox>, SandboxStoreError>;
});
forward_scoped!(WorkspaceStore {
    fn create_workspace(workspace: Workspace) -> Result<(), SandboxStoreError>;
    fn get_workspace(id: &WorkspaceId) -> Result<Option<Workspace>, SandboxStoreError>;
    fn save_workspace(expected_revision: u64, workspace: Workspace) -> Result<(), SandboxStoreError>;
    fn list_workspaces(sandbox_id: &SandboxId, page: &PageRequest) -> Result<Page<Workspace>, SandboxStoreError>;
});
forward_scoped!(WorktreeStore {
    fn create_worktree(worktree: Worktree) -> Result<(), SandboxStoreError>;
    fn get_worktree(id: &WorktreeId) -> Result<Option<Worktree>, SandboxStoreError>;
    fn save_worktree(expected_revision: u64, worktree: Worktree) -> Result<(), SandboxStoreError>;
    fn list_worktrees(workspace_id: &WorkspaceId, page: &PageRequest) -> Result<Page<Worktree>, SandboxStoreError>;
});
forward_scoped!(AgentStore {
    fn create_agent(agent: Agent) -> Result<(), SandboxStoreError>;
    fn get_agent(id: &AgentId) -> Result<Option<Agent>, SandboxStoreError>;
    fn save_agent(expected_revision: u64, agent: Agent) -> Result<(), SandboxStoreError>;
    fn list_agents(owner: &SubjectId, page: &PageRequest) -> Result<Page<Agent>, SandboxStoreError>;
    fn require_legacy_first_message(agent: &Agent) -> Result<(), SandboxStoreError>;
});
forward_scoped!(AgentLogStore {
    fn append_agent_log(agent_id: &AgentId, appended_at: String, kind: AgentLogKind) -> Result<AgentLogEntry, SandboxStoreError>;
    fn agent_log(agent_id: &AgentId, after: u64, limit: u16) -> Result<Vec<AgentLogEntry>, SandboxStoreError>;
});

#[async_trait::async_trait]
impl AgentWorkerStore for ScopedPublicationStore {
    async fn due_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        after: Option<&ScopedCursor<(String, AgentId)>>,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<DuePage<AgentId, (String, AgentId)>, SandboxStoreError> {
        self.0.inner.due_in(scope, now, after, limit, filter).await
    }
    async fn claim_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        retry_revision: Option<u64>,
    ) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
        self.0
            .inner
            .claim_in(scope, candidate, now, retry_revision)
            .await
    }
    async fn due_skills_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        receiver_holds: &BTreeSet<AgentId>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        self.0
            .inner
            .due_skills_in(scope, now, limit, receiver_holds)
            .await
    }
    async fn claim_skill_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        lease_duration: Duration,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        self.0
            .inner
            .claim_skill_in(scope, candidate, now, lease_duration)
            .await
    }
    async fn due_agent_work_filtered(
        &self,
        now: &str,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        self.0.due_agent_work_filtered(now, limit, filter).await
    }
    async fn live_agent_connections(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        self.0.live_agent_connections(page).await
    }
    async fn due_agent_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        self.0.due_agent_work(now, limit).await
    }
    async fn claim_agent_work(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        self.0
            .claim_agent_work(id, holder, now, lease_expires_at)
            .await
    }
    async fn commit_agent_work(
        &self,
        mutation: AgentWorkMutation,
    ) -> Result<(), SandboxStoreError> {
        self.0.commit_agent_work(mutation).await
    }
    async fn commit_agent_skill_result(
        &self,
        mutation: AgentWorkMutation,
        guard: AgentSkillResultGuard,
    ) -> Result<(), SandboxStoreError> {
        self.0.commit_agent_skill_result(mutation, guard).await
    }
}

struct ScopedAuthorityFixture {
    harness: Harness,
    skills: Arc<ScriptedSkills>,
    pending: Agent,
    ownership: Arc<MemoryOwnershipStore>,
    owner: Arc<OwnershipCoordinator>,
}

impl ScopedAuthorityFixture {
    async fn new() -> Self {
        let material = super::super::skill_material_tests::runtime_skill("7.0", 'a', "archive");
        let skills = ScriptedSkills::new([Ok(vec![]), Ok(vec![material])]);
        let (mut harness, ownership, owner) = Harness::with_scoped_startup(skills.clone()).await;
        harness.now = SystemTime::now();
        let admitted = harness.admit("publication-skill", vec![]).await;
        ownership.set_parent(admitted.id.clone(), admitted.sandbox_id.clone());
        let ready = harness.drive_ready(&admitted.id).await;
        AgentOperationService::new(harness.store.clone(), harness.registry.clone())
            .install_skill(
                &Caller::new(
                    ready.owner.clone(),
                    Authorization::new([Capability::UseOwnSandboxes]),
                ),
                &ready.id,
                SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("research"),
                    version: Some("7.0".into()),
                },
            )
            .await
            .unwrap();
        harness.now = SystemTime::now();
        let pending = harness.stored(&ready.id).await;
        Self {
            harness,
            skills,
            pending,
            ownership,
            owner,
        }
    }

    fn inject(&mut self, fault: Fault) -> Arc<PublicationStore> {
        let inner = Arc::new(PublicationStore {
            inner: self.harness.store.clone(),
            attempts: AtomicUsize::new(0),
            fault,
            ownership: Some(self.ownership.clone()),
        });
        let store = Arc::new(ScopedPublicationStore(inner.clone()));
        let mut config = AgentWorkerConfig::new(self.owner.instance_id.clone(), DEPLOYMENT_ID)
            .with_ownership(Some(self.owner.clone()));
        config.lease_duration = Duration::from_secs(30);
        config.retry_delay = Duration::from_secs(1);
        config.open_timeout = Duration::from_secs(2);
        self.harness.worker = AgentWorker::new(
            AgentWorkerDependencies {
                store,
                adapter: self.harness.adapter.clone(),
                skills: self.skills.clone(),
                registry: self.harness.registry.clone(),
                updates: self.harness.updates.clone(),
                operations: AgentOperationService::new(
                    self.harness.store.clone(),
                    self.harness.registry.clone(),
                ),
            },
            config,
        );
        install_memory_startup(&self.harness.worker, self.harness.store.clone());
        inner
    }
}

#[tokio::test(start_paused = true)]
async fn expired_skill_claim_is_not_published_or_reinstalled() {
    let mut fixture = ScopedAuthorityFixture::new().await;
    fixture.harness.backend.record_install_skill_requests();
    let store = fixture.inject(Fault::Abort(Change::Expire));
    let ScopedAuthorityFixture {
        harness: h,
        pending,
        owner,
        ..
    } = fixture;
    let result = h.worker.run_one(&pending.id, h.now).await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(attempts(&store), 1);
    assert_eq!(h.backend.install_skill_requests().len(), 1);
    let saved = h.stored(&pending.id).await;
    let lease = saved
        .work
        .lease
        .as_ref()
        .expect("the original claim is retained");
    assert_eq!(lease.holder, owner.instance_id);
    assert_eq!(lease.fence, pending.work.next_fence);
    assert_eq!(
        lease.expires_at,
        rfc3339_at(h.now + Duration::from_secs(30))
    );
    assert_eq!(
        saved.work.live_skills[0].status,
        AgentSkillInstallStatus::Pending
    );
}

#[tokio::test]
async fn skill_completion_keeps_original_owner_epoch() {
    for change in [Change::None, Change::OwnerReplacement] {
        let mut fixture = ScopedAuthorityFixture::new().await;
        fixture.harness.backend.record_install_skill_requests();
        let store = fixture.inject(Fault::Abort(change));
        let ScopedAuthorityFixture {
            harness: h,
            pending,
            ..
        } = fixture;
        let result = h.worker.run_one(&pending.id, h.now).await;
        let replaced = matches!(change, Change::OwnerReplacement);
        if replaced {
            assert!(result.is_err(), "{result:?}");
        } else {
            assert_eq!(result, Ok(true));
        }
        assert_eq!(attempts(&store), if replaced { 1 } else { 2 });
        assert_eq!(h.backend.install_skill_requests().len(), 1);
        assert_eq!(
            h.stored(&pending.id).await.work.live_skills[0].status,
            if replaced {
                AgentSkillInstallStatus::Pending
            } else {
                AgentSkillInstallStatus::Installed
            }
        );
    }
}

#[tokio::test]
async fn skill_dispatch_refuses_parent_changes_after_material_pin() {
    for change in [
        Change::ParentRuntime,
        Change::ParentPause,
        Change::Workspace,
        Change::Worktree,
    ] {
        let mut fixture = ScopedAuthorityFixture::new().await;
        fixture.harness.backend.record_install_skill_requests();
        // Change the durable parent after recovering the runtime and pinning
        // material, before the worker can dispatch the typed request.
        let store = fixture.inject(Fault::AfterPin(change));
        let ScopedAuthorityFixture {
            harness: h,
            pending,
            ..
        } = fixture;
        let result = h.worker.run_one(&pending.id, h.now).await;
        assert_eq!(h.backend.install_skill_requests().len(), 0, "{change:?}");
        assert_eq!(result, Err(SandboxStoreError::Conflict), "{change:?}");
        assert_eq!(attempts(&store), 0, "{change:?}");
        assert_eq!(
            h.stored(&pending.id).await.work.live_skills[0].status,
            AgentSkillInstallStatus::Pending
        );
    }
}
