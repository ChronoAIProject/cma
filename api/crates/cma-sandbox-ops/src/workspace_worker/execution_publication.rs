//! Publish the original first Workspace execution policy.

use layer2_core::sandbox::{
    store::{SandboxStoreError, WorkspaceLifecycleStore},
    ProvisioningExecution, Workspace,
};

use super::execution::pin_workspace_execution;

// formal: blocked — Publish the exact first execution policy under the original Workspace claim. | Workspace Store write and deployment diagnostic | pin_workspace_execution chooses the exact successor or keeps the stored policy. | workspace_config::publishes_only_the_first_policy_under_the_original_claim
pub async fn publish_workspace_execution(
    store: &dyn WorkspaceLifecycleStore,
    mut workspace: Workspace,
    holder: &str,
    execution: ProvisioningExecution,
    observed: impl FnOnce(&Workspace, Option<&SandboxStoreError>),
) -> Result<Workspace, SandboxStoreError> {
    if let Some(expected) = pin_workspace_execution(&mut workspace, holder, execution)? {
        let result = store.save_workspace(expected, workspace.clone()).await;
        observed(&workspace, result.as_ref().err());
        result?;
    }
    Ok(workspace)
}
