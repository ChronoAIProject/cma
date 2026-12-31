//! Build the single durable Workspace execution-pin proposal.
use layer2_core::sandbox::{store::SandboxStoreError, ProvisioningExecution, Workspace};

use super::{
    authority::claimed_fence,
    execution_rules::{workspace_execution_pin, WorkspaceExecutionPin},
};

// formal: blocked — Preserve pinned execution or create the exact first-pin proposal under the current holder. | layer2-core Workspace and ProvisioningExecution, claiming error and record mutation | workspace_execution_pin proves preserve/save/overflow and the successor revision; claimed_fence checks holder before saving. | workspace_config::first_policy_pin_preserves_original_execution_and_refuses_foreign_claim
pub fn pin_workspace_execution(
    workspace: &mut Workspace,
    holder: &str,
    execution: ProvisioningExecution,
) -> Result<Option<u64>, SandboxStoreError> {
    let previous = workspace.revision;
    let plan = workspace_execution_pin(workspace.work.execution.is_some(), previous);
    match plan {
        WorkspaceExecutionPin::Retain => Ok(None),
        WorkspaceExecutionPin::Save(revision) => {
            claimed_fence(workspace, holder)?;
            workspace.work.execution = Some(execution);
            workspace.revision = revision;
            Ok(Some(previous))
        }
        WorkspaceExecutionPin::Overflow => Err(SandboxStoreError::Conflict),
    }
}
