//! Reserve the exact lifecycle hierarchy before runtime preparation completes.
use super::*;
use cma_sandbox_ops::lifecycle_validation_rules::recorded_lifecycle_agent;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Agent, SandboxOrigin, WorkspaceOrigin, WorkspaceServiceError};
use layer2_core::WorkspaceId;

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
        let sandbox = self
            .sandbox
            .read(caller, sandbox_id)
            .await
            .map_err(sandbox_error)?;
        if sandbox.origin
            != (SandboxOrigin::Lifecycle {
                operation_id: operation_id.into(),
            })
            || sandbox.profile.id != sandbox_profile.id
            || sandbox.profile.revision != sandbox_profile.revision
            || sandbox.profile.content.workspace_profiles.as_slice()
                != std::slice::from_ref(workspace_profile)
        {
            return Err(AgentLifecycleProvisioningError::Conflict(
                "the recorded Sandbox does not match its lifecycle configuration".into(),
            ));
        }
        if matches!(
            sandbox.status,
            SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
        ) {
            return Err(AgentLifecycleProvisioningError::Conflict(
                "Sandbox provisioning failed".into(),
            ));
        }
        let cold_create = sandbox.status == SandboxStatus::Provisioning
            && sandbox
                .operation_lease()
                .is_some_and(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox);
        let existing = if cold_create {
            None
        } else {
            self.recorded_bootstrap_workspace(caller, sandbox_id, workspace_profile)
                .await?
        };
        if let Some(id) = existing {
            return Ok(id);
        }
        // Cold replay must check the persisted Bootstrap ID under the admission lock
        // before this ID can reach Agent admission.
        let result = self
            .workspaces
            .create_profile_workspace_with_claim(
                &sandbox,
                workspace_profile,
                0,
                lifecycle_token.map(|token| (operation_id, token)),
            )
            .await;
        match result {
            Ok(workspace) => Ok(workspace.id),
            Err(WorkspaceServiceError::SandboxNotReady) => {
                // The provisioning worker may have admitted the same origin
                // and activated its parent after our initial read.
                if cold_create {
                    let current = self
                        .sandbox
                        .read(caller, sandbox_id)
                        .await
                        .map_err(sandbox_error)?;
                    // A fenced Create no longer admits children, but the provider
                    // has not proved rollback. Leave terminal publication to it.
                    if current.status == SandboxStatus::Provisioning
                        && current.operation_lease().is_some_and(|lease| {
                            lease.op_kind == MajorOpKind::ProvisionSandbox
                                && lease.phase == OpExecPhase::FencingRollback
                        })
                    {
                        return Err(AgentLifecycleProvisioningError::Unavailable);
                    }
                    if current.status != SandboxStatus::Active {
                        return Err(workspace_error(WorkspaceServiceError::SandboxNotReady));
                    }
                }
                self.recorded_bootstrap_workspace(caller, sandbox_id, workspace_profile)
                    .await?
                    .ok_or_else(|| {
                        AgentLifecycleProvisioningError::Conflict(
                            "the Sandbox no longer accepts its startup workspace".into(),
                        )
                    })
            }
            Err(error) => Err(workspace_error(error)),
        }
    }

    async fn recorded_bootstrap_workspace(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        profile: &WorkspaceProfileRef,
    ) -> Result<Option<WorkspaceId>, AgentLifecycleProvisioningError> {
        let page = self
            .workspaces
            .list(caller, sandbox_id, &Default::default())
            .await
            .map_err(workspace_error)?;
        let mut matches = page
            .items
            .into_iter()
            .filter(|workspace| workspace.origin == (WorkspaceOrigin::SandboxProfile { index: 0 }));
        let Some(workspace) = matches.next() else {
            return Ok(None);
        };
        if matches.next().is_some()
            || workspace.profile.id != profile.id
            || workspace.profile.revision != profile.revision
            || workspace.sandbox_id != *sandbox_id
        {
            return Err(AgentLifecycleProvisioningError::Conflict(
                "the recorded workspace does not match its lifecycle configuration".into(),
            ));
        }
        Ok(Some(workspace.id))
    }
}

pub(super) fn validate_recorded_agent(
    agent: &Agent,
    sandbox_id: &SandboxId,
    workspace_id: &WorkspaceId,
    operation_id: &str,
) -> Result<(), AgentLifecycleProvisioningError> {
    let lifecycle_origin = match &agent.origin {
        AgentOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        _ => None,
    };
    if !recorded_lifecycle_agent(
        agent.sandbox_id.as_str(),
        agent.workspace_id.as_str(),
        lifecycle_origin,
        sandbox_id.as_str(),
        workspace_id.as_str(),
        operation_id,
    ) {
        return Err(AgentLifecycleProvisioningError::Conflict(
            "the recorded Agent belongs to another lifecycle context".into(),
        ));
    }
    Ok(())
}
