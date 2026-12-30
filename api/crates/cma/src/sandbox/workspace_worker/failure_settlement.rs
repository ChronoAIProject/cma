//! Publish failed Workspace preparation under the original work fence.
use super::*;
use crate::sandbox::lifecycle_diagnostics::{End, Operation};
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
        let repository_runtime = sandbox
            .runtime
            .as_ref()
            .filter(|binding| {
                workspace.is_initial_preparation()
                    && matches!(
                        workspace.source,
                        WorkspaceSource::RepositorySnapshot { .. }
                            | WorkspaceSource::PublicRepositorySnapshot { .. }
                    )
                    && !failure.retryable
                    && matches!(
                        failure.class,
                        "repository_connection_required"
                            | "repository_unavailable"
                            | "repository_ref_not_found"
                            | "repository_archive_unavailable"
                            | "repository_source_invalid"
                    )
                    && binding.provision_generation
                        == Some(sandbox.lifecycle.runtime_generation_high_water)
            })
            .map(|binding| {
                Box::new(RepositoryPreparationRuntime {
                    binding: binding.clone(),
                    generation: sandbox.lifecycle.runtime_generation_high_water,
                    key_generation: sandbox.credential.key_generation,
                })
            });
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
        workspace.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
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
        if failure.retryable {
            let delay = if failure.custody_deferred {
                self.config.pending_delay()
            } else {
                self.config.retry_delay
            };
            return self.reschedule(workspace, now + delay).await;
        }
        let expected = workspace.revision;
        claimed_fence(&workspace, &self.config.holder)?;
        let diagnostics = Operation::workspace(&workspace);
        let stamp = rfc3339_at(now);
        workspace.work.reset_schedule(stamp.clone());
        let typed = failure.typed();
        if workspace.status == WorkspaceStatus::Preparing {
            if let Some(recovery) = workspace.work.prepare_recovery.as_mut() {
                let attempt = recovery
                    .attempts
                    .last_mut()
                    .filter(|attempt| attempt.failed.is_none() && attempt.completion.is_none())
                    .ok_or(SandboxStoreError::WorkspaceRecoveryConflict)?;
                attempt.failed = Some(typed.clone());
            }
        }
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
