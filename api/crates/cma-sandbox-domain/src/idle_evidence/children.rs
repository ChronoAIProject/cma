//! Proved order of the checks for a Sandbox without a live Agent.

use crate::inactivity::quiet::read_time;
use crate::inactivity::InactivityPauseRefusal;
use crate::pause::{
    activity_old_enough, agentless_child, agentless_workspace, AgentlessChild, AgentlessWorkspace,
    WorkspaceSettlement,
};
use crate::runtime_binding::RuntimeBinding;
use crate::status::{AgentStatus, WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("children_spec.rs");

/// The stored parts of the Sandbox itself.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct IdleParent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub created_at: &'a str,
    pub last_activity_at: &'a str,
    pub runtime: Option<&'a RuntimeBinding>,
}

/// The stored parts of one retained Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct IdleAgent<'a, Lease> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub status: AgentStatus,
    pub settled: bool,
    pub lease: Option<&'a Lease>,
    pub active_turn: Option<u64>,
    pub queued: usize,
    pub updated_at: &'a str,
}

/// The stored parts of one retained Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct IdleWorkspace<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub status: WorkspaceStatus,
    pub settled: bool,
    pub created_at: &'a str,
    pub ready_at: Option<&'a str>,
    pub removed_at: Option<&'a str>,
}

// Rule — A time that cannot be read is invalid. A readable one is refused as recent until the threshold has passed.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures idle_time_rule(at, now, threshold, recent, refusal)))]
pub fn idle_time_refusal(
    at: &str,
    now: u64,
    threshold: u64,
    recent: InactivityPauseRefusal,
) -> Option<InactivityPauseRefusal> {
    match read_time(at) {
        Some(at) if activity_old_enough(now, at, threshold) => None,
        Some(_) => Some(recent),
        None => Some(InactivityPauseRefusal::InvalidActivityTime),
    }
}

// Rule — The Sandbox itself is checked first: its creation, its last activity, then its runtime and the start of that runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures idle_parent_rule(parent, now, threshold, refusal)))]
pub fn idle_parent_refusal(
    parent: IdleParent<'_>,
    now: u64,
    threshold: u64,
) -> Option<InactivityPauseRefusal> {
    let recent = InactivityPauseRefusal::RecentSandboxActivity;
    if let Some(refusal) = idle_time_refusal(parent.created_at, now, threshold, recent) {
        return Some(refusal);
    }
    if let Some(refusal) = idle_time_refusal(parent.last_activity_at, now, threshold, recent) {
        return Some(refusal);
    }
    match parent.runtime {
        Some(runtime) => idle_time_refusal(
            runtime.bound_at.as_str(),
            now,
            threshold,
            InactivityPauseRefusal::RecentRuntimeActivity,
        ),
        None => Some(InactivityPauseRefusal::InvalidRuntime),
    }
}

// Rule — A retained Agent belongs to this Sandbox and owner and is not live. It has no work left, and its last change is old enough.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures retained_agent_idle_rule(parent, agent, now, threshold, refusal)))]
pub fn idle_agent_refusal<Lease>(
    parent: IdleParent<'_>,
    agent: &IdleAgent<'_, Lease>,
    now: u64,
    threshold: u64,
) -> Option<InactivityPauseRefusal> {
    match agentless_child(
        parent.sandbox,
        parent.owner,
        agent.sandbox,
        agent.owner,
        agent.status.is_live(),
        agent.settled,
        agent.lease.is_some(),
        agent.active_turn,
        agent.queued > 0,
    ) {
        AgentlessChild::InvalidIdentity => Some(InactivityPauseRefusal::InvalidAgentSet),
        AgentlessChild::PendingWork => Some(InactivityPauseRefusal::PendingAgentWork),
        AgentlessChild::Quiet => idle_time_refusal(
            agent.updated_at,
            now,
            threshold,
            InactivityPauseRefusal::RecentAgentActivity,
        ),
    }
}

// Rule — A retained Workspace belongs to this Sandbox and owner and is ready or removed without work left. Its creation and that last step are old enough.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures idle_workspace_rule(parent, workspace, now, threshold, refusal)))]
pub fn idle_workspace_refusal(
    parent: IdleParent<'_>,
    workspace: &IdleWorkspace<'_>,
    now: u64,
    threshold: u64,
) -> Option<InactivityPauseRefusal> {
    let settlement = match workspace.status {
        WorkspaceStatus::Ready => WorkspaceSettlement::Ready(workspace.ready_at),
        WorkspaceStatus::Removed => WorkspaceSettlement::Removed(workspace.removed_at),
        _ => WorkspaceSettlement::Pending,
    };
    let recent = InactivityPauseRefusal::RecentWorkspaceActivity;
    match agentless_workspace(
        parent.sandbox,
        parent.owner,
        workspace.sandbox,
        workspace.owner,
        workspace.settled,
        settlement,
    ) {
        AgentlessWorkspace::InvalidIdentity => Some(InactivityPauseRefusal::InvalidStoredEvidence),
        AgentlessWorkspace::PendingWork => Some(InactivityPauseRefusal::PendingWorkspaceWork),
        AgentlessWorkspace::MissingTime => Some(InactivityPauseRefusal::InvalidActivityTime),
        AgentlessWorkspace::Settled(settled_at) => {
            if let Some(refusal) = idle_time_refusal(workspace.created_at, now, threshold, recent) {
                return Some(refusal);
            }
            idle_time_refusal(settled_at, now, threshold, recent)
        }
    }
}

// Rule — A Sandbox without a live Agent is idle when nothing refuses it. The first reason decides: the observation time, the Sandbox, each Agent, then each Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures agentless_idle_rule(parent, agents@, workspaces@, observed_at, threshold, refusal)))]
pub fn first_idle_refusal<Lease>(
    parent: IdleParent<'_>,
    agents: &[IdleAgent<'_, Lease>],
    workspaces: &[IdleWorkspace<'_>],
    observed_at: &str,
    threshold: u64,
) -> Option<InactivityPauseRefusal> {
    let Some(now) = read_time(observed_at) else {
        return Some(InactivityPauseRefusal::InvalidActivityTime);
    };
    if let Some(refusal) = idle_parent_refusal(parent, now, threshold) {
        return Some(refusal);
    }
    let mut place = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            place <= agents@.len(),
            time_of(observed_at@) == Some(now),
            parent_idle_refusal(parent, now, threshold) is None,
            agents_idle(parent, agents@, place as int, now, threshold),
        decreases agents@.len() - place,
    ))]
    while place < agents.len() {
        let refusal = idle_agent_refusal(parent, &agents[place], now, threshold);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(refusal == agent_idle_refusal(parent, agents@[place as int], now, threshold));
        }
        if refusal.is_some() {
            return refusal;
        }
        place += 1;
    }
    let mut place = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            place <= workspaces@.len(),
            time_of(observed_at@) == Some(now),
            parent_idle_refusal(parent, now, threshold) is None,
            agents_idle(parent, agents@, agents@.len() as int, now, threshold),
            workspaces_idle(parent, workspaces@, place as int, now, threshold),
        decreases workspaces@.len() - place,
    ))]
    while place < workspaces.len() {
        let refusal = idle_workspace_refusal(parent, &workspaces[place], now, threshold);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(refusal == workspace_idle_refusal(parent, workspaces@[place as int], now, threshold));
        }
        if refusal.is_some() {
            return refusal;
        }
        place += 1;
    }
    None
}
