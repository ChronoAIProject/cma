//! Bind authenticated lifecycle bootstrap to the existing services and API errors.
use super::*;
use cma_sandbox_ops::agent_lifecycle_bootstrap as operations;
use layer2_core::{sandbox::Agent, WorkspaceId};

impl InlineAgentLifecycle {
    pub(super) async fn reserve_bootstrap_workspace(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        sandbox_profile: &SandboxProfileRef,
        workspace_profile: &WorkspaceProfileRef,
        operation_id: &str,
        lifecycle_token: Option<&str>,
    ) -> Result<WorkspaceId, AgentLifecycleProvisioningError> {
        operations::reserve_bootstrap_workspace(
            &self.sandbox,
            &self.workspaces,
            caller,
            operations::BootstrapTarget {
                sandbox_id,
                sandbox_profile,
                workspace_profile,
                operation_id,
                lifecycle_token,
            },
        )
        .await
        .map_err(bootstrap_error)
    }
}

pub(super) fn validate_recorded_agent(
    agent: &Agent,
    sandbox_id: &SandboxId,
    workspace_id: &WorkspaceId,
    operation_id: &str,
) -> Result<(), AgentLifecycleProvisioningError> {
    operations::validate_recorded_agent(agent, sandbox_id, workspace_id, operation_id)
        .map_err(bootstrap_error)
}

fn bootstrap_error(error: operations::BootstrapError) -> AgentLifecycleProvisioningError {
    match error {
        operations::BootstrapError::Sandbox(error) => sandbox_error(error),
        operations::BootstrapError::Workspace(error) => workspace_error(error),
        operations::BootstrapError::Conflict(detail) => {
            AgentLifecycleProvisioningError::Conflict(detail)
        }
        operations::BootstrapError::Unavailable => AgentLifecycleProvisioningError::Unavailable,
    }
}
