//! A lifecycle store with injectable failures at selected I/O boundaries.
use super::*;
use layer2_core::agent_ownership::{Authority, DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::*;
use layer2_core::sandbox::{AgentLogEntry, Worktree};
use std::collections::BTreeSet;

pub(in crate::sandbox::agent_worker_tests) struct Store<S = InMemorySandboxStore> {
    pub inner: Arc<S>,
    read_delays: Mutex<BTreeMap<(&'static str, usize), Duration>>,
    pub agent_reads: Mutex<Vec<AgentId>>,
    pub delayed_observations: Mutex<Vec<AgentId>>,
    pub failures: Mutex<BTreeMap<(&'static str, usize), SandboxStoreError>>,
    pub calls: Mutex<BTreeMap<&'static str, usize>>,
    pub cancel_claim: Mutex<Option<Arc<Authority>>>,
    pub observed_startup: Mutex<Option<AgentStartupClaim>>,
}
impl<S> Store<S> {
    pub fn new(inner: Arc<S>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            read_delays: Mutex::default(),
            agent_reads: Mutex::default(),
            delayed_observations: Mutex::default(),
            failures: Mutex::default(),
            calls: Mutex::default(),
            cancel_claim: Mutex::default(),
            observed_startup: Mutex::default(),
        })
    }
    pub fn fail(&self, method: &'static str, call: usize, error: SandboxStoreError) {
        self.failures.lock().unwrap().insert((method, call), error);
    }
    pub fn delay_read(&self, method: &'static str, call: usize, delay: Duration) {
        self.read_delays
            .lock()
            .unwrap()
            .insert((method, call), delay);
    }
    async fn observe_read(&self, method: &'static str) -> Result<(), SandboxStoreError> {
        let call = self.observe(method)?;
        let delay = self.read_delays.lock().unwrap().remove(&(method, call));
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        Ok(())
    }
    async fn cancel_after_claim(&self) {
        let cancel = self.cancel_claim.lock().unwrap().take();
        if let Some(authority) = cancel {
            authority.revoke();
            std::future::pending::<()>().await;
        }
    }

    fn observe(&self, method: &'static str) -> Result<usize, SandboxStoreError> {
        let mut calls = self.calls.lock().unwrap();
        let count = calls.entry(method).or_default();
        *count += 1;
        match self.failures.lock().unwrap().remove(&(method, *count)) {
            Some(error) => Err(error),
            None => Ok(*count),
        }
    }
}

#[async_trait::async_trait]
impl<S: SandboxStore> SandboxStore for Store<S> {
    async fn create_sandbox(&self, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        self.observe("create_sandbox")?;
        self.inner.create_sandbox(sandbox).await
    }
    async fn get_sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.observe_read("get_sandbox").await?;
        self.inner.get_sandbox(id).await
    }
    async fn save_sandbox(
        &self,
        expected_revision: u64,
        sandbox: Sandbox,
    ) -> Result<(), SandboxStoreError> {
        self.observe("save_sandbox")?;
        self.inner.save_sandbox(expected_revision, sandbox).await
    }
    async fn list_sandboxes(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.observe("list_sandboxes")?;
        self.inner.list_sandboxes(owner, page).await
    }
}

#[async_trait::async_trait]
impl<S: WorkspaceStore> WorkspaceStore for Store<S> {
    async fn create_workspace(&self, workspace: Workspace) -> Result<(), SandboxStoreError> {
        self.observe("create_workspace")?;
        self.inner.create_workspace(workspace).await
    }
    async fn get_workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.observe("get_workspace")?;
        self.inner.get_workspace(id).await
    }
    async fn save_workspace(
        &self,
        expected_revision: u64,
        workspace: Workspace,
    ) -> Result<(), SandboxStoreError> {
        self.observe("save_workspace")?;
        self.inner
            .save_workspace(expected_revision, workspace)
            .await
    }
    async fn list_workspaces(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Workspace>, SandboxStoreError> {
        self.observe("list_workspaces")?;
        self.inner.list_workspaces(sandbox_id, page).await
    }
}

#[async_trait::async_trait]
impl<S: WorktreeStore> WorktreeStore for Store<S> {
    async fn create_worktree(&self, worktree: Worktree) -> Result<(), SandboxStoreError> {
        self.observe("create_worktree")?;
        self.inner.create_worktree(worktree).await
    }
    async fn get_worktree(&self, id: &WorktreeId) -> Result<Option<Worktree>, SandboxStoreError> {
        self.observe("get_worktree")?;
        self.inner.get_worktree(id).await
    }
    async fn save_worktree(
        &self,
        expected_revision: u64,
        worktree: Worktree,
    ) -> Result<(), SandboxStoreError> {
        self.observe("save_worktree")?;
        self.inner.save_worktree(expected_revision, worktree).await
    }
    async fn list_worktrees(
        &self,
        workspace_id: &WorkspaceId,
        page: &PageRequest,
    ) -> Result<Page<Worktree>, SandboxStoreError> {
        self.observe("list_worktrees")?;
        self.inner.list_worktrees(workspace_id, page).await
    }
}

#[async_trait::async_trait]
impl<S: AgentStore> AgentStore for Store<S> {
    async fn create_agent(&self, agent: Agent) -> Result<(), SandboxStoreError> {
        self.observe("create_agent")?;
        self.inner.create_agent(agent).await
    }
    async fn get_agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
        self.agent_reads.lock().unwrap().push(id.clone());
        self.observe_read("get_agent").await?;
        if self.delayed_observations.lock().unwrap().contains(id) {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        self.inner.get_agent(id).await
    }
    async fn save_agent(
        &self,
        expected_revision: u64,
        agent: Agent,
    ) -> Result<(), SandboxStoreError> {
        self.observe("save_agent")?;
        self.inner.save_agent(expected_revision, agent).await
    }
    async fn list_agents(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        self.observe("list_agents")?;
        self.inner.list_agents(owner, page).await
    }
}

#[async_trait::async_trait]
impl<S: AgentLogStore> AgentLogStore for Store<S> {
    async fn append_agent_log(
        &self,
        agent_id: &AgentId,
        appended_at: String,
        kind: AgentLogKind,
    ) -> Result<AgentLogEntry, SandboxStoreError> {
        self.observe("append_agent_log")?;
        self.inner
            .append_agent_log(agent_id, appended_at, kind)
            .await
    }
    async fn agent_log(
        &self,
        agent_id: &AgentId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.observe("agent_log")?;
        self.inner.agent_log(agent_id, after, limit).await
    }
}

#[async_trait::async_trait]
impl<S: AgentWorkerStore> AgentWorkerStore for Store<S> {
    async fn due_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        after: Option<&ScopedCursor<(String, AgentId)>>,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<DuePage<AgentId, (String, AgentId)>, SandboxStoreError> {
        self.observe_read("due_agent_work").await?;
        self.inner.due_in(scope, now, after, limit, filter).await
    }

    async fn claim_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        retry_revision: Option<u64>,
    ) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
        self.observe("claim_agent_work")?;
        let claim = self
            .inner
            .claim_in(scope, candidate, now, retry_revision)
            .await?;
        if let Some(startup) = &claim {
            *self.observed_startup.lock().unwrap() = Some(startup.clone());
            self.cancel_after_claim().await;
        }
        Ok(claim)
    }

    async fn due_skills_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        receiver_holds: &BTreeSet<AgentId>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        self.observe_read("due_skills_in").await?;
        self.inner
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
        self.observe("claim_skill_in")?;
        self.inner
            .claim_skill_in(scope, candidate, now, lease_duration)
            .await
    }

    async fn startup_custody(
        &self,
        claim: &AgentStartupClaim,
        renew: Option<&ActiveOpLease>,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        self.observe_read("startup_custody").await?;
        self.inner.startup_custody(claim, renew).await
    }

    async fn startup_recovery_custody(
        &self,
        claim: &AgentStartupClaim,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        self.observe_read("startup_recovery_custody").await?;
        self.inner.startup_recovery_custody(claim).await
    }

    async fn publish_startup_ready(
        &self,
        claim: &AgentStartupClaim,
        proof: &AgentStartupReady,
        appended_at: &str,
    ) -> Result<AgentStartupPublication, SandboxStoreError> {
        self.observe("commit_agent_work")?;
        self.inner
            .publish_startup_ready(claim, proof, appended_at)
            .await
    }

    async fn live_agent_connections(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        self.observe("live_agent_connections")?;
        self.inner.live_agent_connections(page).await
    }
    async fn live_agent_connections_in(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        after: Option<&layer2_core::agent_ownership::ScopedCursor<AgentId>>,
        limit: u16,
    ) -> Result<
        layer2_core::agent_ownership::DuePage<AgentConnectionRecoveryCandidate, AgentId>,
        SandboxStoreError,
    > {
        self.observe("live_agent_connections")?;
        self.inner
            .live_agent_connections_in(scope, after, limit)
            .await
    }
    async fn due_agent_work_filtered(
        &self,
        now: &str,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        self.observe("due_agent_work")?;
        self.inner.due_agent_work_filtered(now, limit, filter).await
    }
    async fn claim_agent_work(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        self.observe("claim_agent_work")?;
        let result = self
            .inner
            .claim_agent_work(id, holder, now, lease_expires_at)
            .await;
        self.cancel_after_claim().await;
        result
    }
    async fn commit_agent_work(
        &self,
        mutation: AgentWorkMutation,
    ) -> Result<(), SandboxStoreError> {
        self.observe("commit_agent_work")?;
        self.inner.commit_agent_work(mutation).await
    }
}
