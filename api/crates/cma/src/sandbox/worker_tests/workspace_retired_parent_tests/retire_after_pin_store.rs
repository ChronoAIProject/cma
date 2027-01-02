use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStore, AgentControlStoreError, AgentDeleteRequest,
    AgentStopRequest, AgentStore, Page, PageRequest, SandboxLifecycleCommand,
    SandboxLifecycleCommandResult, SandboxStore, SandboxStoreError, SandboxTransaction,
    SandboxTransactionStore, WorkLeaseGrant, WorkspacePreparationCompletion, WorkspaceStore,
    WorkspaceWorkerStore,
};
use layer2_core::sandbox::{Agent, Sandbox, SandboxStatus, Workspace};
use layer2_core::{AgentId, SandboxId, SubjectId, WorkspaceId};

/// Retires the parent immediately after pre-effect pin so a worker holding a
/// pre-retirement `WorkAuthority::parent()` observes `Retiring` in `runtime()`.
pub(super) struct RetireAfterPinStore {
    pub(super) inner: Arc<MongoSandboxStore>,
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
            let inner = self.inner.clone();
            let parent_id = self.parent_id.clone();
            tokio::spawn(async move {
                let mut parent = inner.get_sandbox(&parent_id).await?.unwrap();
                let rev = parent.revision;
                parent.status = SandboxStatus::Retiring;
                parent.revision += 1;
                inner.save_sandbox(rev, parent).await
            })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))??;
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
    async fn workspace_operation(
        &self,
        workspace: &Workspace,
    ) -> Result<(ActiveOpLease, u64), SandboxStoreError> {
        self.inner.workspace_operation(workspace).await
    }

    async fn reconcile_workspace_initialization(
        &self,
        claimed: &Workspace,
        lease: &ActiveOpLease,
        at: &str,
        adapter: &dyn layer3_adapter::SandboxAdapter,
        deployment: &str,
    ) -> Result<
        cma_operation_runner::workspace::displacement::WorkspaceDisplacement,
        SandboxStoreError,
    > {
        self.inner
            .reconcile_workspace_initialization(claimed, lease, at, adapter, deployment)
            .await
    }

    async fn settle_offline_workspace_work(
        &self,
        workspace: &Workspace,
        at: String,
    ) -> Result<bool, SandboxStoreError> {
        self.inner
            .settle_offline_workspace_work(workspace, at)
            .await
    }

    async fn advance_workspace_removal_children(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
        self.inner
            .advance_workspace_removal_children(claimed, parent, lease, at)
            .await
    }

    async fn fence_expired_workspace_effect(
        &self,
        claimed: &Workspace,
        lease: &ActiveOpLease,
    ) -> Result<(), SandboxStoreError> {
        self.inner
            .fence_expired_workspace_effect(claimed, lease)
            .await
    }

    async fn pin_workspace_effect_target(
        &self,
        claimed: &Workspace,
        lease: &ActiveOpLease,
        parent: &Sandbox,
        removal_agents: &[Agent],
    ) -> Result<(), SandboxStoreError> {
        self.inner
            .pin_workspace_effect_target(claimed, lease, parent, removal_agents)
            .await
    }

    async fn publish_workspace_initialization(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        initialized: Workspace,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        self.inner
            .publish_workspace_initialization(claimed, parent, lease, initialized, at)
            .await
    }

    async fn publish_workspace_initialization_discard(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        self.inner
            .publish_workspace_initialization_discard(claimed, parent, lease, at)
            .await
    }

    async fn publish_workspace_removal(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        self.inner
            .publish_workspace_removal(claimed, parent, lease, at)
            .await
    }

    async fn due_workspace_work_in(
        &self,
        scope: &WorkScope<'_>,
        now: &str,
        after: Option<&ScopedCursor<(String, WorkspaceId)>>,
        limit: u16,
    ) -> Result<DuePage<Workspace, (String, WorkspaceId)>, SandboxStoreError> {
        self.inner
            .due_workspace_work_in(scope, now, after, limit)
            .await
    }

    async fn claim_workspace_work_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<Workspace>,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.inner
            .claim_workspace_work_in(scope, candidate, now, lease_expires_at)
            .await
    }

    async fn scope_workspace_publication<'a>(
        &'a self,
        work: std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<bool, SandboxStoreError>> + Send + 'a>,
        >,
    ) -> Result<bool, SandboxStoreError> {
        self.inner.scope_workspace_publication(work).await
    }

    async fn prepared_workspace_completion(
        &self,
        sandbox: &Sandbox,
        workspace: &Workspace,
    ) -> Result<Option<WorkspacePreparationCompletion>, SandboxStoreError> {
        self.inner
            .prepared_workspace_completion(sandbox, workspace)
            .await
    }

    async fn due_workspace_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<WorkspaceId>, SandboxStoreError> {
        self.inner.due_workspace_work(now, limit).await
    }

    async fn due_workspace_work_after(
        &self,
        now: &str,
        after: Option<&(String, WorkspaceId)>,
        limit: u16,
    ) -> Result<(Vec<WorkspaceId>, Option<(String, WorkspaceId)>), SandboxStoreError> {
        self.inner.due_workspace_work_after(now, after, limit).await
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
