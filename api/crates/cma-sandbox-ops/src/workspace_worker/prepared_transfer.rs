//! Transfer the original prepared Workspace under its admitted operation.

use std::time::SystemTime;

use layer2_core::{
    rfc3339_at,
    sandbox::{
        store::{SandboxStoreError, WorkspaceLifecycleStore, WorkspacePreparationCompletion},
        Sandbox, Workspace,
    },
};
use layer3_adapter::{AdapterError, SandboxAdapter};

use super::{
    authority::workspace_effect_budget,
    prepared::{accepts_prepared_completion, inspect_prepared, transfer_is_eligible},
};

pub enum PreparedTransferFailure {
    Inspection(AdapterError),
    InvalidReceipt,
}

// formal: blocked — Check eligibility before reading the original parent and preparation. | WorkspaceLifecycleStore futures | transfer_is_eligible | prepared_workspace::inspects_exact_retained_runtime_once
pub async fn read_prepared_transfer(
    store: &dyn WorkspaceLifecycleStore,
    workspace: &Workspace,
) -> Result<Option<(Sandbox, WorkspacePreparationCompletion)>, SandboxStoreError> {
    if !transfer_is_eligible(workspace) {
        return Ok(None);
    }
    let Some(parent) = store.get_sandbox(&workspace.sandbox_id).await? else {
        return Ok(None);
    };
    let Some(completed) = store
        .prepared_workspace_completion(&parent, workspace)
        .await?
    else {
        return Ok(None);
    };
    Ok(Some((parent, completed)))
}

// formal: blocked — Read and qualify the original lease and provider observation before pinning and publishing the exact prepared Workspace. | WorkspaceLifecycleStore, SandboxAdapter and wall clock | workspace_effect_budget, inspect_prepared, accepts_prepared_completion | prepared_workspace::inspects_exact_retained_runtime_once
pub async fn publish_prepared_transfer(
    store: &dyn WorkspaceLifecycleStore,
    adapter: &dyn SandboxAdapter,
    deployment_id: &str,
    workspace: &Workspace,
    sandbox: &Sandbox,
    completed: WorkspacePreparationCompletion,
) -> Result<Result<(), PreparedTransferFailure>, SandboxStoreError> {
    let (lease, _) = store.workspace_operation(workspace).await?;
    workspace_effect_budget(&lease)?;
    if let Err(error) = inspect_prepared(adapter, sandbox, deployment_id).await {
        return Ok(Err(PreparedTransferFailure::Inspection(error)));
    }
    if !accepts_prepared_completion(workspace, &completed)? {
        return Ok(Err(PreparedTransferFailure::InvalidReceipt));
    }
    let mut next = workspace.clone();
    next.record_resolved_commit(completed.prepare.resolved_commit)
        .map_err(|_| SandboxStoreError::Corrupt("prepared Workspace commit invalid".into()))?;
    store
        .pin_workspace_effect_target(workspace, &lease, sandbox, &[])
        .await?;
    store
        .publish_workspace_initialization(
            workspace,
            sandbox,
            &lease,
            next,
            &rfc3339_at(SystemTime::now()),
        )
        .await?;
    Ok(Ok(()))
}
