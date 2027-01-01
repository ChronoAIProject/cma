//! Publish a Workspace preparation failure under the original work fence.

use std::time::SystemTime;

use layer2_core::{
    rfc3339_at,
    sandbox::{
        store::{
            RepositoryPreparationRuntime, SandboxStoreError, SandboxTransaction,
            WorkspaceLifecycleStore,
        },
        SandboxEventKind, TypedFailure, Workspace, WorkspaceStatus,
    },
};

use super::{
    authority::claimed_fence,
    config::WorkspaceWorkerConfig,
    workspace_settlement::record_failed_preparation_attempt,
    workspace_settlement_rules::{
        workspace_failure_action, workspace_retry_revision, WorkspaceFailureAction,
    },
};

pub struct FailureSettlement {
    pub failure: TypedFailure,
    pub retryable: bool,
    pub custody_deferred: bool,
}

// formal: blocked — Apply the original holder fence and save the retried work at its next revision. | WorkspaceLifecycleStore and wall clock | workspace_claimed_fence, workspace_retry_revision | workspace_settlement::settlement_driver_keeps_retry_and_terminal_custody
pub async fn reschedule_workspace(
    store: &dyn WorkspaceLifecycleStore,
    mut workspace: Workspace,
    holder: &str,
    ready_at: SystemTime,
) -> Result<(), SandboxStoreError> {
    let expected = workspace.revision;
    let fence = claimed_fence(&workspace, holder)?;
    workspace
        .work
        .retry(holder, fence, rfc3339_at(ready_at))
        .map_err(|_| SandboxStoreError::Conflict)?;
    workspace.revision = workspace_retry_revision(expected).ok_or(SandboxStoreError::Conflict)?;
    store.save_workspace(expected, workspace).await
}

// formal: blocked — Reschedule retryable work or commit the exact failed Workspace and event under the same claim. | WorkspaceLifecycleStore, wall clock and diagnostic callback | workspace_failure_action, workspace_retry_revision, record_failed_preparation_attempt | workspace_settlement::settlement_driver_keeps_retry_and_terminal_custody
pub async fn settle_workspace_failure<Diagnostic>(
    store: &dyn WorkspaceLifecycleStore,
    config: &WorkspaceWorkerConfig,
    mut workspace: Workspace,
    now: SystemTime,
    settlement: FailureSettlement,
    repository_runtime: Option<Box<RepositoryPreparationRuntime>>,
    diagnostic: impl FnOnce(&Workspace) -> Option<Diagnostic>,
) -> Result<Option<Diagnostic>, SandboxStoreError> {
    let delay = match workspace_failure_action(settlement.retryable, settlement.custody_deferred) {
        WorkspaceFailureAction::Retry => Some(config.retry_delay),
        WorkspaceFailureAction::WaitForCustody => Some(config.pending_delay()),
        WorkspaceFailureAction::Settle => None,
    };
    if let Some(delay) = delay {
        reschedule_workspace(store, workspace, &config.holder, now + delay).await?;
        return Ok(None);
    }

    let expected = workspace.revision;
    claimed_fence(&workspace, &config.holder)?;
    let diagnostic = diagnostic(&workspace);
    let stamp = rfc3339_at(now);
    workspace.work.reset_schedule(stamp.clone());
    let typed = settlement.failure;
    record_failed_preparation_attempt(&mut workspace, &typed)?;
    workspace
        .transition(WorkspaceStatus::Failed, stamp.clone(), Some(typed.clone()))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let id = workspace.id.clone();
    store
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
    Ok(diagnostic)
}
