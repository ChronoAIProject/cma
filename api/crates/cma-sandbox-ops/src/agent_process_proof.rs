//! Qualification of retained Agent control against the current domain records.
use crate::retained_control_rules::{
    close_parent_authority, stop_home_identity, stop_runtime_binding, CloseParents,
};
use layer2_core::sandbox::store::AgentStopReceipt;
use layer2_core::sandbox::{Agent, Sandbox, SandboxStatus, Workspace, WorkspaceStatus, Worktree};

// formal: blocked — Legacy aggregate and prerequisite validation; exact parent and Workspace admission use the proved rule before the existing validation | retained_control::parent_projection_preserves_stop_and_restart_admission
pub fn parents_permit_close_proof(
    agent: &Agent,
    sandbox: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
    settle_stop: bool,
) -> bool {
    close_parent_authority(CloseParents {
        agent_sandbox: agent.sandbox_id.as_str(),
        agent_owner: agent.owner.as_str(),
        agent_workspace: agent.workspace_id.as_str(),
        sandbox: sandbox.id.as_str(),
        sandbox_owner: sandbox.owner.as_str(),
        sandbox_active: sandbox.status == SandboxStatus::Active,
        operation_pending: sandbox.in_flight_operation().is_some(),
        runtime_present: sandbox.runtime.is_some(),
        workspace: workspace.id.as_str(),
        workspace_sandbox: workspace.sandbox_id.as_str(),
        workspace_owner: workspace.owner.as_str(),
        workspace_ready: workspace.status == WorkspaceStatus::Ready,
        workspace_removing: workspace.status == WorkspaceStatus::Removing,
        settle_stop,
    }) && agent.validate_prerequisites(worktree).is_ok()
}

// formal: blocked — Legacy retained Home attachment/hash and runtime record projections; exact Stop coordinates and Home identity use the proved rules | retained_control::stop_receipt_matches_current_home_and_boot
pub fn stop_matches_runtime(stop: &AgentStopReceipt, sandbox: &Sandbox) -> bool {
    sandbox.runtime.as_ref().is_some_and(|binding| {
        stop_runtime_binding(
            sandbox.id.as_str(),
            stop.runtime.sandbox_id.as_str(),
            binding.provision_generation,
            stop.runtime.generation,
            binding.boot_id.as_deref(),
            &stop.runtime.boot_id,
        )
    }) && stop_home_identity(
        sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|attachment| attachment.identity().ok())
            .as_deref(),
        &stop.runtime.home_identity,
    )
}
