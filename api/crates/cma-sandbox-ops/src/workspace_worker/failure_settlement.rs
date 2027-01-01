//! Publish failed Workspace preparation under the original work fence.
use super::*;
use crate::sandbox::lifecycle_diagnostics::{End, Operation};
use cma_sandbox_ops::workspace_worker::{
    workspace_settlement::{record_failed_preparation_attempt, repository_preparation_evidence},
    workspace_settlement_rules::{
        workspace_failure_action, workspace_retry_revision, WorkspaceFailureAction,
    },
};
use layer2_core::sandbox::store::{RepositoryPreparationRuntime, SandboxTransaction};

impl WorkspaceWorker {
    pub(super) async fn handle_failure(
        &self,
        workspace: Workspace,
        failure: WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.settle_failure(workspace, failure, now, None).await
    }

    pub(super) async fn handle_prepare_failure(
        &self,
        workspace: Workspace,
        failure: WorkerFailure,
        now: SystemTime,
        sandbox: &Sandbox,
    ) -> Result<(), SandboxStoreError> {
        let repository_runtime =
            repository_preparation_evidence(&workspace, sandbox, failure.class, failure.retryable)
                .map(Box::new);
        self.settle_failure(workspace, failure, now, repository_runtime)
            .await
    }

    pub(super) async fn reschedule(
        &self,
        mut workspace: Workspace,
        ready_at: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let expected = workspace.revision;
        let fence = claimed_fence(&workspace, &self.config.holder)?;
        workspace
            .work
            .retry(&self.config.holder, fence, rfc3339_at(ready_at))
            .map_err(|_| SandboxStoreError::Conflict)?;
        workspace.revision =
            workspace_retry_revision(expected).ok_or(SandboxStoreError::Conflict)?;
        self.dependencies
            .store
            .save_workspace(expected, workspace)
            .await
    }

    async fn settle_failure(
        &self,
        mut workspace: Workspace,
        failure: WorkerFailure,
        now: SystemTime,
        repository_runtime: Option<Box<RepositoryPreparationRuntime>>,
    ) -> Result<(), SandboxStoreError> {
        self.record_prepare_failure(&mut workspace, &failure);
        let delay = match workspace_failure_action(failure.retryable, failure.custody_deferred) {
            WorkspaceFailureAction::Retry => Some(self.config.retry_delay),
            WorkspaceFailureAction::WaitForCustody => Some(self.config.pending_delay()),
            WorkspaceFailureAction::Settle => None,
        };
        if let Some(delay) = delay {
            return self.reschedule(workspace, now + delay).await;
        }
        let expected = workspace.revision;
        claimed_fence(&workspace, &self.config.holder)?;
        let diagnostics = Operation::workspace(&workspace);
        let stamp = rfc3339_at(now);
        workspace.work.reset_schedule(stamp.clone());
        let typed = failure.typed();
        record_failed_preparation_attempt(&mut workspace, &typed)?;
        workspace
            .transition(WorkspaceStatus::Failed, stamp.clone(), Some(typed.clone()))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let id = workspace.id.clone();
        self.dependencies
            .store
            .commit(SandboxTransaction::SaveWorkspaceAndAppend {
                repository_runtime,
                expected_revision: expected,
                workspace: Box::new(workspace),
                event_at: stamp,
                event: SandboxEventKind::WorkspaceFailed {
                    workspace_id: id,
                    failure: typed,
                },
            })
            .await?;
        if let Some(diagnostics) = diagnostics {
            diagnostics.finished(End::Failed);
        }
        Ok(())
    }
}
