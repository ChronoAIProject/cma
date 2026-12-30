//! Reserve the exact lifecycle hierarchy before runtime preparation completes.
use crate::lifecycle_bootstrap::{
    bootstrap_admission, bootstrap_recovery, lifecycle_bootstrap_profile,
    lifecycle_bootstrap_workspace, BootstrapAdmission, BootstrapParentLease, BootstrapParentStatus,
    BootstrapRecovery, BootstrapWorkspace, BootstrapWorkspaceSelection,
};
use crate::lifecycle_validation_rules::recorded_lifecycle_agent;
use layer2_core::profiles::{SandboxProfileRef, WorkspaceProfileRef};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    Agent, AgentOrigin, Sandbox, SandboxOrigin, SandboxService, SandboxServiceError, SandboxStatus,
    WorkspaceOrigin, WorkspaceService, WorkspaceServiceError,
};
use layer2_core::{Caller, SandboxId, WorkspaceId};

#[derive(Debug)]
pub enum BootstrapError {
    Sandbox(SandboxServiceError),
    Workspace(WorkspaceServiceError),
    Conflict(String),
    Unavailable,
}

pub struct BootstrapTarget<'a> {
    pub sandbox_id: &'a SandboxId,
    pub sandbox_profile: &'a SandboxProfileRef,
    pub workspace_profile: &'a WorkspaceProfileRef,
    pub operation_id: &'a str,
    pub lifecycle_token: Option<&'a str>,
}

// formal: blocked — Sandbox and Workspace service effects carry the original caller and lease. The bootstrap_admission, bootstrap_recovery and lifecycle_bootstrap_profile rules qualify the observed state. | lifecycle_bootstrap::bootstrap_parent_routes
pub async fn reserve_bootstrap_workspace(
    sandboxes: &SandboxService,
    workspaces: &WorkspaceService,
    caller: &Caller,
    BootstrapTarget {
        sandbox_id,
        sandbox_profile,
        workspace_profile,
        operation_id,
        lifecycle_token,
    }: BootstrapTarget<'_>,
) -> Result<WorkspaceId, BootstrapError> {
    let sandbox = sandboxes
        .read(caller, sandbox_id)
        .await
        .map_err(BootstrapError::Sandbox)?;
    let origin = match &sandbox.origin {
        SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
        _ => None,
    };
    let workspace_profiles: Vec<_> = sandbox
        .profile
        .content
        .workspace_profiles
        .iter()
        .map(|profile| (profile.id.as_str(), profile.revision))
        .collect();
    if !lifecycle_bootstrap_profile(
        origin,
        operation_id,
        (sandbox.profile.id.as_str(), sandbox.profile.revision),
        (sandbox_profile.id.as_str(), sandbox_profile.revision),
        &workspace_profiles,
        (workspace_profile.id.as_str(), workspace_profile.revision),
    ) {
        return Err(BootstrapError::Conflict(
            "the recorded Sandbox does not match its lifecycle configuration".into(),
        ));
    }
    let (status, lease) = observed_parent(&sandbox);
    let cold_create = match bootstrap_admission(status, lease) {
        BootstrapAdmission::ParentFailed => {
            return Err(BootstrapError::Conflict(
                "Sandbox provisioning failed".into(),
            ));
        }
        BootstrapAdmission::ReserveUnderColdCreate => true,
        BootstrapAdmission::ReadExisting => {
            if let Some(id) =
                recorded_bootstrap_workspace(workspaces, caller, sandbox_id, workspace_profile)
                    .await?
            {
                return Ok(id);
            }
            false
        }
    };
    // Cold replay must check the persisted Bootstrap ID under the admission lock
    // before this ID can reach Agent admission.
    let result = workspaces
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
                let current = sandboxes
                    .read(caller, sandbox_id)
                    .await
                    .map_err(BootstrapError::Sandbox)?;
                // A fenced Create no longer admits children, but the provider
                // has not proved rollback. Leave terminal publication to it.
                let (status, lease) = observed_parent(&current);
                match bootstrap_recovery(status, lease) {
                    BootstrapRecovery::AwaitRollback => return Err(BootstrapError::Unavailable),
                    BootstrapRecovery::ReadExisting => {}
                    BootstrapRecovery::NotReady => {
                        return Err(BootstrapError::Workspace(
                            WorkspaceServiceError::SandboxNotReady,
                        ));
                    }
                }
            }
            recorded_bootstrap_workspace(workspaces, caller, sandbox_id, workspace_profile)
                .await?
                .ok_or_else(|| {
                    BootstrapError::Conflict(
                        "the Sandbox no longer accepts its startup workspace".into(),
                    )
                })
        }
        Err(error) => Err(BootstrapError::Workspace(error)),
    }
}

// formal: blocked — The Sandbox aggregate and borrowed lease project the original status and operation tags for bootstrap_admission and bootstrap_recovery. | lifecycle_bootstrap::bootstrap_parent_routes
fn observed_parent(sandbox: &Sandbox) -> (BootstrapParentStatus, BootstrapParentLease) {
    let status = match sandbox.status {
        SandboxStatus::Active => BootstrapParentStatus::Active,
        SandboxStatus::Provisioning => BootstrapParentStatus::Provisioning,
        SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired => {
            BootstrapParentStatus::Terminal
        }
        _ => BootstrapParentStatus::Other,
    };
    let lease = match sandbox.operation_lease() {
        Some(lease) if lease.op_kind == MajorOpKind::ProvisionSandbox => {
            if lease.phase == OpExecPhase::FencingRollback {
                BootstrapParentLease::FencingRollback
            } else {
                BootstrapParentLease::Provision
            }
        }
        _ => BootstrapParentLease::Other,
    };
    (status, lease)
}

// formal: blocked — The Workspace service supplies the first page. lifecycle_bootstrap_workspace selects its exact original slot. | lifecycle_bootstrap::lifecycle_bootstrap_workspace_rule
async fn recorded_bootstrap_workspace(
    workspaces: &WorkspaceService,
    caller: &Caller,
    sandbox_id: &SandboxId,
    profile: &WorkspaceProfileRef,
) -> Result<Option<WorkspaceId>, BootstrapError> {
    let page = workspaces
        .list(caller, sandbox_id, &Default::default())
        .await
        .map_err(BootstrapError::Workspace)?;
    let candidates: Vec<_> = page
        .items
        .iter()
        .map(|workspace| BootstrapWorkspace {
            profile_slot: match workspace.origin {
                WorkspaceOrigin::SandboxProfile { index } => Some(index),
                _ => None,
            },
            parent: workspace.sandbox_id.as_str(),
            profile: (workspace.profile.id.as_str(), workspace.profile.revision),
        })
        .collect();
    match lifecycle_bootstrap_workspace(
        &candidates,
        sandbox_id.as_str(),
        (profile.id.as_str(), profile.revision),
    ) {
        BootstrapWorkspaceSelection::Missing => Ok(None),
        BootstrapWorkspaceSelection::Conflict => Err(BootstrapError::Conflict(
            "the recorded workspace does not match its lifecycle configuration".into(),
        )),
        BootstrapWorkspaceSelection::Exact(index) => Ok(page
            .items
            .into_iter()
            .nth(index)
            .map(|workspace| workspace.id)),
    }
}

// formal: blocked — Project the original Agent aggregate's parent IDs and origin to recorded_lifecycle_agent. | lifecycle_validation::recorded_lifecycle_agent_rule
pub fn validate_recorded_agent(
    agent: &Agent,
    sandbox_id: &SandboxId,
    workspace_id: &WorkspaceId,
    operation_id: &str,
) -> Result<(), BootstrapError> {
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
        return Err(BootstrapError::Conflict(
            "the recorded Agent belongs to another lifecycle context".into(),
        ));
    }
    Ok(())
}
