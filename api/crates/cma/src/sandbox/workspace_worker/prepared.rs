//! Transfer only actual, durable preparation receipts after one fresh native observation.
use super::*;
use crate::sandbox::lifecycle_diagnostics::{End, Operation};
use cma_sandbox_ops::workspace_worker::prepared::{
    accepts_prepared_completion, inspect_prepared, transfer_is_eligible,
};

impl WorkspaceWorker {
    pub(super) async fn transfer_prepared(
        &self,
        workspace: &Workspace,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        if !transfer_is_eligible(workspace) {
            return Ok(false);
        }
        let Some(sandbox) = self
            .dependencies
            .store
            .get_sandbox(&workspace.sandbox_id)
            .await?
        else {
            return Ok(false);
        };
        let Some(completed) = self
            .dependencies
            .store
            .prepared_workspace_completion(&sandbox, workspace)
            .await?
        else {
            return Ok(false);
        };
        self.complete_prepared(workspace, &sandbox, completed, now)
            .await?;
        Ok(true)
    }

    pub(in crate::sandbox) async fn complete_prepared(
        &self,
        workspace: &Workspace,
        sandbox: &Sandbox,
        completed: layer2_core::sandbox::store::WorkspacePreparationCompletion,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let (lease, _) = self
            .dependencies
            .store
            .workspace_operation(workspace)
            .await?;
        super::support::workspace_effect_budget(&lease)?;
        let result = inspect_prepared(
            self.dependencies.adapter.as_ref(),
            sandbox,
            &self.config.deployment_id,
        )
        .await;
        if let Err(error) = result {
            let mut failure = failure(error);
            failure.retryable = true;
            self.handle_failure(workspace.clone(), failure, now).await?;
            return Ok(());
        }
        if !accepts_prepared_completion(workspace, &completed)? {
            let mut failure = WorkerFailure::invalid_receipt();
            failure.retryable = true;
            self.handle_failure(workspace.clone(), failure, now).await?;
            return Ok(());
        }
        let mut next = workspace.clone();
        next.record_resolved_commit(completed.prepare.resolved_commit)
            .map_err(|_| SandboxStoreError::Corrupt("prepared Workspace commit invalid".into()))?;
        self.dependencies
            .store
            .pin_workspace_effect_target(workspace, &lease, sandbox, &[])
            .await?;
        self.dependencies
            .store
            .publish_workspace_initialization(
                workspace,
                sandbox,
                &lease,
                next,
                &rfc3339_at(SystemTime::now()),
            )
            .await?;
        Operation::workspace_finished(workspace, End::Succeeded);
        Ok(())
    }
}
