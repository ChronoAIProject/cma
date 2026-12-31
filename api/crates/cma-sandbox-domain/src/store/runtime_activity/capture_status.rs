use crate::status::{AgentStatus, SandboxStatus, WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capture_status_spec.rs");

/// An in-flight operation or lifecycle transition is active unless a failed update is parked.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_sandbox_rule(status, in_flight, parked_update, result)))]
pub fn capture_sandbox_active(status: SandboxStatus, in_flight: bool, parked_update: bool) -> bool {
    !parked_update
        && (in_flight
            || matches!(
                status,
                SandboxStatus::Provisioning
                    | SandboxStatus::Pausing
                    | SandboxStatus::Reviving
                    | SandboxStatus::Rotating
                    | SandboxStatus::Retiring
            ))
}

/// A starting or removing Workspace and any retained lease indicate activity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_workspace_rule(status, leased, result)))]
pub fn capture_workspace_active(status: WorkspaceStatus, leased: bool) -> bool {
    leased || matches!(status, WorkspaceStatus::Preparing | WorkspaceStatus::Removing)
}

/// A deleted Agent's former turn is historical. Its pending work, queue and
/// incomplete deletion still count as activity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_agent_rule(status, settled, queued, turn, blocked, deleted_at, debt, result)))]
pub fn capture_agent_active(
    status: AgentStatus,
    settled: bool,
    queued: usize,
    turn: Option<u64>,
    blocked: bool,
    deleted_at: Option<&str>,
    debt: usize,
) -> bool {
    if !settled || queued != 0 || blocked {
        return true;
    }
    if matches!(status, AgentStatus::Deleted) {
        return deleted_at.is_none() || debt != 0;
    }
    turn.is_some()
        || matches!(
            status,
            AgentStatus::Starting
                | AgentStatus::Working
                | AgentStatus::WaitingApproval
                | AgentStatus::Stopping
                | AgentStatus::Restarting
                | AgentStatus::Deleting
        )
}
