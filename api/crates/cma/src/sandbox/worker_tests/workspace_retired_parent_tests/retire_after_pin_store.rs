use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStore, AgentControlStoreError, AgentDeleteRequest,
    AgentStopRequest, AgentStore, Page, PageRequest, SandboxLifecycleCommand,
    SandboxLifecycleCommandResult, SandboxStore, SandboxStoreError, SandboxTransaction,
    SandboxTransactionStore, WorkLeaseGrant, WorkspaceStore, WorkspaceWorkerStore,
};
use layer2_core::sandbox::{Agent, InMemorySandboxStore, Sandbox, SandboxStatus, Workspace};
use layer2_core::{AgentId, SandboxId, SubjectId, WorkspaceId};

/// Retires the parent immediately after pre-effect pin so a worker holding a
/// pre-retirement `WorkAuthority::parent()` observes `Retiring` in `runtime()`.
pub(super) struct RetireAfterPinStore {
    pub(super) inner: Arc<InMemorySandboxStore>,
    pub(super) parent_id: SandboxId,
    pub(super) retire_once: AtomicBool,
}

#[async_trait::async_trait]
impl SandboxStore for RetireAfterPinStore {
    async fn create_sandbox(&self, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        self.inner.create_sandbox(sandbox).await
    }

    async fn get_sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.inner.get_sandbox(id).await
    }

    async fn save_sandbox(
        &self,
        expected_revision: u64,
        sandbox: Sandbox,
    ) -> Result<(), SandboxStoreError> {
        self.inner.save_sandbox(expected_revision, sandbox).await
    }

    async fn list_sandboxes(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.list_sandboxes(owner, page).await
    }
}

#[async_trait::async_trait]
impl WorkspaceStore for RetireAfterPinStore {
    async fn create_workspace(&self, workspace: Workspace) -> Result<(), SandboxStoreError> {
        self.inner.create_workspace(workspace).await
    }

    async fn get_workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.inner.get_workspace(id).await
    }

    async fn save_workspace(
        &self,
        expected_revision: u64,
        workspace: Workspace,
    ) -> Result<(), SandboxStoreError> {
        let is_pin = workspace.work.execution.is_some() && workspace.work.lease.is_some();
        self.inner
            .save_workspace(expected_revision, workspace)
            .await?;
        if is_pin && self.retire_once.swap(false, Ordering::SeqCst) {
            let mut parent = self.inner.get_sandbox(&self.parent_id).await?.unwrap();
            let rev = parent.revision;
            parent.status = SandboxStatus::Retiring;
            parent.revision += 1;
            self.inner.save_sandbox(rev, parent).await?;
        }
        Ok(())
    }

    async fn list_workspaces(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Workspace>, SandboxStoreError> {
        self.inner.list_workspaces(sandbox_id, page).await
    }
}

#[async_trait::async_trait]
impl WorkspaceWorkerStore for RetireAfterPinStore {
    async fn due_workspace_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<WorkspaceId>, SandboxStoreError> {
        self.inner.due_workspace_work(now, limit).await
    }

    async fn claim_workspace_work(
        &self,
        id: &WorkspaceId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.inner
            .claim_workspace_work(id, holder, now, lease_expires_at)
            .await
    }

    async fn renew_workspace_work(
        &self,
        claimed: &Workspace,
        now: &str,
        requested_until: &str,
    ) -> Result<Option<String>, SandboxStoreError> {
        self.inner
            .renew_workspace_work(claimed, now, requested_until)
            .await
    }

    async fn renew_workspace_authority(
        &self,
        claimed: &Workspace,
        now: &str,
        requested_until: &str,
    ) -> Result<Option<WorkLeaseGrant>, SandboxStoreError> {
        self.inner
            .renew_workspace_authority(claimed, now, requested_until)
            .await
    }
}

#[async_trait::async_trait]
impl AgentStore for RetireAfterPinStore {
    async fn create_agent(&self, agent: Agent) -> Result<(), SandboxStoreError> {
        self.inner.create_agent(agent).await
    }

    async fn get_agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
        self.inner.get_agent(id).await
    }

    async fn save_agent(
        &self,
        expected_revision: u64,
        agent: Agent,
    ) -> Result<(), SandboxStoreError> {
        self.inner.save_agent(expected_revision, agent).await
    }

    async fn list_agents(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        self.inner.list_agents(owner, page).await
    }
}

#[async_trait::async_trait]
impl AgentControlStore for RetireAfterPinStore {
    async fn schedule_agent_stop(
        &self,
        request: AgentStopRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        self.inner.schedule_agent_stop(request).await
    }

    async fn schedule_agent_delete(
        &self,
        request: AgentDeleteRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        self.inner.schedule_agent_delete(request).await
    }
}

#[async_trait::async_trait]
impl SandboxTransactionStore for RetireAfterPinStore {
    async fn commit(&self, transaction: SandboxTransaction) -> Result<(), SandboxStoreError> {
        self.inner.commit(transaction).await
    }

    async fn commit_sandbox_lifecycle_command(
        &self,
        current: &Sandbox,
        command: &SandboxLifecycleCommand,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError> {
        self.inner
            .commit_sandbox_lifecycle_command(current, command)
            .await
    }
}
