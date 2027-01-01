//! Decide whether the command of a first message may run now.
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::resource_access::ResourceOwner;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored command beside the one that the caller supplies.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimProof {
    /// Both have the same claim, or both have none.
    pub same_claim: bool,
    pub has_ended: bool,
    /// Whether the stored lease still lives. Nothing without a lease.
    pub lease_lives: Option<bool>,
}

/// The lane of an Agent beside the command that wants it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LaneProof {
    /// Another command holds the lane now.
    pub is_leased: bool,
    pub order: u64,
    pub last_order: u64,
    /// The fence of the expired claim of this command.
    pub expired_fence: Option<u64>,
    pub next_fence: u64,
}

/// The names that lead from a Sandbox to its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LineageProof<'a> {
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub agent: &'a str,
    pub owner: &'a str,
    pub workspace_sandbox: &'a str,
    pub workspace_owner: &'a str,
    pub workspace_is_ready: bool,
    pub worktree_agent: Option<&'a str>,
    pub worktree_workspace: &'a str,
    pub worktree_sandbox: &'a str,
    pub worktree_owner: &'a str,
    pub worktree_is_ready: bool,
}

// Rule — A row is held as soon as a cleanup is admitted for it or runs on it.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures execution_cleanup_rule(admission, execution, held)))]
pub fn is_held_by_cleanup(admission: bool, execution: bool) -> bool {
    admission || execution
}

// Rule — Only a live Agent that nobody has asked to stop runs a command.
#[cfg_attr(verus_keep_ghost, verus_spec(executes => ensures execution_agent_rule(is_live, is_stopping, executes)))]
pub fn agent_executes(is_live: bool, is_stopping: bool) -> bool {
    is_live && !is_stopping
}

// Rule — A caller runs the command only under the stored claim, before the command has ended and while the lease lives. A command without any claim on both sides has no lease that could expire.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures execution_claim_rule(proof, current)))]
pub fn claim_is_current(proof: ClaimProof) -> bool {
    let lives = match proof.lease_lives {
        Some(lives) => lives,
        None => true,
    };
    proof.same_claim && !proof.has_ended && lives
}

// Rule — A command can be claimed only unchanged, while it waits and before its time in the queue is over.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures execution_ready_rule(is_unchanged, waits, is_expired, ready)))]
pub fn command_is_ready(is_unchanged: bool, waits: bool, is_expired: bool) -> bool {
    is_unchanged && waits && !is_expired
}

// Rule — The lane is free when no lease lives on it, when it has already counted this command, and when its next fence is above the fence of an expired claim.
#[cfg_attr(verus_keep_ghost, verus_spec(free => ensures execution_lane_rule(proof, free)))]
pub fn lane_is_free(proof: LaneProof) -> bool {
    let fence_is_new = match proof.expired_fence {
        Some(expired) => proof.next_fence > expired,
        None => true,
    };
    !proof.is_leased && proof.order <= proof.last_order && fence_is_new
}

// Rule — A Sandbox that has failed, or that retires or has retired, runs no command.
#[cfg_attr(verus_keep_ghost, verus_spec(executes => ensures execution_parent_rule(status, executes)))]
pub fn parent_executes(status: SandboxStatus) -> bool {
    match status {
        SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired => false,
        SandboxStatus::Provisioning
        | SandboxStatus::Active
        | SandboxStatus::Pausing
        | SandboxStatus::Paused
        | SandboxStatus::Reviving
        | SandboxStatus::Rotating => true,
    }
}

// Rule — The Workspace and the Worktree must be ready, belong to the owner of the Agent, and lead from its Sandbox to the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures execution_lineage_rule(proof, ready)))]
pub fn lineage_is_ready(proof: LineageProof<'_>) -> bool {
    let has_agent = match proof.worktree_agent {
        Some(agent) => agent == proof.agent,
        None => false,
    };
    proof.workspace_sandbox == proof.sandbox
        && proof.workspace_owner == proof.owner
        && proof.workspace_is_ready
        && has_agent
        && proof.worktree_workspace == proof.workspace
        && proof.worktree_sandbox == proof.sandbox
        && proof.worktree_owner == proof.owner
        && proof.worktree_is_ready
}

// Rule — A bound first message counts a new attempt only under the fence of an execution. A message without a binding never has such a fence.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures execution_attempt_rule(attempts, is_fenced, fits)))]
pub fn attempt_is_fenced(attempts: Option<(u32, u32)>, is_fenced: bool) -> bool {
    match attempts {
        Some((before, after)) => before == after || is_fenced,
        None => !is_fenced,
    }
}

// Rule — A command runs only for the owner under whose policy it was admitted. A person and an organization are two owners, also with the same subject.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures execution_owner_rule(owner, named, same)))]
pub fn owner_is_named(owner: &ResourceOwner, named: &ResourceOwner) -> bool {
    match owner {
        ResourceOwner::Person { subject } => match named {
            ResourceOwner::Person { subject: named } => subject.as_str() == named.as_str(),
            ResourceOwner::Organization { .. } => false,
        },
        ResourceOwner::Organization { subject } => match named {
            ResourceOwner::Organization { subject: named } => subject.as_str() == named.as_str(),
            ResourceOwner::Person { .. } => false,
        },
    }
}
