//! Complete persisted child evidence for inactivity without a live Agent.
use crate::agent::Agent;
use crate::inactivity::InactivityPauseRefusal as Refusal;
use crate::pause::{
    activity_old_enough, agentless_child, agentless_workspace, AgentlessChild, AgentlessWorkspace,
    WorkspaceSettlement,
};
use crate::sandbox::Sandbox;
use crate::status::WorkspaceStatus;
use crate::workspace::Workspace;

pub fn agentless_idle_with_children<Request>(
    sandbox: &Sandbox<Request>,
    agents: &[Agent],
    workspaces: &[Workspace],
    observed_at: &str,
    threshold: u64,
) -> bool {
    agentless_idle_refusal(sandbox, agents, workspaces, observed_at, threshold).is_none()
}

// formal: open — Prove refusal order across actual Sandbox and child activity observations.
pub fn agentless_idle_refusal<Request>(
    sandbox: &Sandbox<Request>,
    agents: &[Agent],
    workspaces: &[Workspace],
    observed_at: &str,
    threshold: u64,
) -> Option<Refusal> {
    let Some(now) = cma_types::seconds_from_rfc3339(observed_at) else {
        return Some(Refusal::InvalidActivityTime);
    };
    let time_refusal = |at: &str, recent: Refusal| match cma_types::seconds_from_rfc3339(at) {
        Some(at) if activity_old_enough(now, at, threshold) => None,
        Some(_) => Some(recent),
        None => Some(Refusal::InvalidActivityTime),
    };
    for at in [&sandbox.created_at, &sandbox.last_activity_at] {
        if let Some(refusal) = time_refusal(at, Refusal::RecentSandboxActivity) {
            return Some(refusal);
        }
    }
    let Some(runtime) = &sandbox.runtime else {
        return Some(Refusal::InvalidRuntime);
    };
    if let Some(refusal) = time_refusal(&runtime.bound_at, Refusal::RecentRuntimeActivity) {
        return Some(refusal);
    }
    for agent in agents {
        match agentless_child(
            sandbox.id.as_str(),
            sandbox.owner.as_str(),
            agent.sandbox_id.as_str(),
            agent.owner.as_str(),
            agent.status.is_live(),
            agent.work.is_settled(),
            agent.work.lease.is_some(),
            agent.conversation.active_turn,
            !agent.conversation.queued_messages.is_empty(),
        ) {
            AgentlessChild::InvalidIdentity => return Some(Refusal::InvalidAgentSet),
            AgentlessChild::PendingWork => return Some(Refusal::PendingAgentWork),
            AgentlessChild::Quiet => {}
        }
        if let Some(refusal) = time_refusal(&agent.updated_at, Refusal::RecentAgentActivity) {
            return Some(refusal);
        }
    }
    for workspace in workspaces {
        let settlement = match workspace.status {
            WorkspaceStatus::Ready => WorkspaceSettlement::Ready(workspace.ready_at.as_deref()),
            WorkspaceStatus::Removed => {
                WorkspaceSettlement::Removed(workspace.removed_at.as_deref())
            }
            _ => WorkspaceSettlement::Pending,
        };
        let settled = match agentless_workspace(
            sandbox.id.as_str(),
            sandbox.owner.as_str(),
            workspace.sandbox_id.as_str(),
            workspace.owner.as_str(),
            workspace.work_is_settled(),
            settlement,
        ) {
            AgentlessWorkspace::InvalidIdentity => return Some(Refusal::InvalidStoredEvidence),
            AgentlessWorkspace::PendingWork => return Some(Refusal::PendingWorkspaceWork),
            AgentlessWorkspace::MissingTime => return Some(Refusal::InvalidActivityTime),
            AgentlessWorkspace::Settled(at) => at,
        };
        for at in [workspace.created_at.as_str(), settled] {
            if let Some(refusal) = time_refusal(at, Refusal::RecentWorkspaceActivity) {
                return Some(refusal);
            }
        }
    }
    None
}
