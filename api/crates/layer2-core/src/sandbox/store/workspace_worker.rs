use async_trait::async_trait;

use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use crate::ids::WorkspaceId;
use crate::sandbox::lifecycle::ActiveOpLease;

use super::{Agent, Sandbox, SandboxStoreError, Workspace};

pub type WorkspaceDueKey = (String, WorkspaceId);

/// Exact receipts for a Workspace whose preparation completed before admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePreparationCompletion {
    pub prepare: layer3_adapter::WorkspaceReceipt,
    pub setup: layer3_adapter::SetupReceipt,
}

/// Durable workspace lifecycle discovery and lease fencing.
#[async_trait]
pub trait WorkspaceWorkerStore: Send + Sync {
    /// Read current custody and the fence that originally admitted the operation.
    async fn workspace_operation(
        &self,
        _workspace: &Workspace,
    ) -> Result<(ActiveOpLease, u64), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace operation custody is unavailable",
        ))
    }

    /// Convert an in-flight removal when the persisted parent proves it is offline.
    async fn settle_offline_workspace_work(
        &self,
        _workspace: &Workspace,
        _at: String,
    ) -> Result<bool, SandboxStoreError> {
        Ok(false)
    }

    /// Fence normal completion after the original operation budget expires.
    async fn fence_expired_workspace_effect(
        &self,
        _claimed: &Workspace,
        _lease: &ActiveOpLease,
    ) -> Result<(), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace rollback is unavailable",
        ))
    }

    /// Bind the first effect to one parent incarnation across worker takeovers.
    async fn pin_workspace_effect_target(
        &self,
        _claimed: &Workspace,
        _lease: &ActiveOpLease,
        _parent: &Sandbox,
        _removal_agents: &[Agent],
    ) -> Result<(), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Workspace effect target custody is unavailable",
        ))
    }

    /// Publish a verified initialization and its event under the same operation.
    async fn publish_workspace_initialization(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _initialized: Workspace,
        _at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace initialization publication is unavailable",
        ))
    }

    /// Publish failed initialization after the admitted effect has been cleared.
    async fn publish_workspace_initialization_discard(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Workspace discard publication is unavailable",
        ))
    }

    /// Publish completion after the runtime confirms the requested removal.
    async fn publish_workspace_removal(
        &self,
        _claimed: &Workspace,
        _parent: &Sandbox,
        _lease: &ActiveOpLease,
        _at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "fenced Workspace removal publication is unavailable",
        ))
    }

    /// Carry the due record through claim so stale selections cannot claim a successor.
    async fn due_workspace_work_in(
        &self,
        _scope: &WorkScope<'_>,
        _now: &str,
        _after: Option<&ScopedCursor<WorkspaceDueKey>>,
        _limit: u16,
    ) -> Result<DuePage<Workspace, WorkspaceDueKey>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "scoped Workspace discovery is unavailable",
        ))
    }

    async fn claim_workspace_work_in(
        &self,
        _scope: &WorkScope<'_>,
        _candidate: &ScopedCandidate<Workspace>,
        _now: String,
        _lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "scoped Workspace claims are unavailable",
        ))
    }

    /// Carry the persistence adapter's publication context into dependent stores.
    /// The captured claim and monotonic validity remain in WorkAuthority.
    async fn scope_workspace_publication<'a>(
        &'a self,
        work: std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<bool, SandboxStoreError>> + Send + 'a>,
        >,
    ) -> Result<bool, SandboxStoreError> {
        work.await
    }

    /// Exact durable preparation evidence for this admitted Workspace and current parent.
    /// The worker must independently inspect that runtime before publishing Ready.
    async fn prepared_workspace_completion(
        &self,
        _sandbox: &Sandbox,
        _workspace: &Workspace,
    ) -> Result<Option<WorkspacePreparationCompletion>, SandboxStoreError> {
        Ok(None)
    }

    async fn due_workspace_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<WorkspaceId>, SandboxStoreError>;
    async fn claim_workspace_work(
        &self,
        id: &WorkspaceId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError>;
    /// Keep the original holder/fence and revision; expired authority cannot be
    /// renewed. Durable implementations use server time, not the caller hint.
    async fn renew_workspace_work(
        &self,
        claimed: &Workspace,
        now: &str,
        requested_until: &str,
    ) -> Result<Option<String>, SandboxStoreError>;
    async fn renew_workspace_authority(
        &self,
        _claimed: &Workspace,
        _now: &str,
        _requested_until: &str,
    ) -> Result<Option<super::WorkLeaseGrant>, SandboxStoreError> {
        Err(SandboxStoreError::Conflict)
    }
}
