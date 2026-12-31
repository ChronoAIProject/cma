//! Decide whether the parents and the receiver of a starting Agent are the ones that it needs.

use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored parents beside the Agent that starts below them.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartingParents<'a> {
    pub agent: &'a str,
    pub agent_owner: &'a str,
    pub sandbox: &'a str,
    pub sandbox_owner: &'a str,
    pub sandbox_status: SandboxStatus,
    pub has_runtime: bool,
    pub workspace: &'a str,
    pub workspace_sandbox: &'a str,
    pub workspace_status: WorkspaceStatus,
    pub worktree_agent: Option<&'a str>,
    pub worktree_owner: &'a str,
    pub worktree_sandbox: &'a str,
    pub worktree_workspace: &'a str,
    pub worktree_status: WorktreeStatus,
}

/// The stored lease of a parent, with its fence as it was written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentLease {
    Absent,
    Fence(i64),
    Unreadable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentLeaseRefusal {
    Unreadable,
    Negative,
}

/// One receiver by its Agent, its member and the epoch of its ownership.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NamedReceiver<'a> {
    pub agent: &'a str,
    pub member: &'a str,
    pub epoch: Option<u64>,
}

// Rule — An Agent starts only in its own Worktree, below a ready Workspace of a running Sandbox of its owner.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures starting_parents_rule(parents, live)))]
pub fn parents_live(parents: &StartingParents<'_>) -> bool {
    let own_worktree = match parents.worktree_agent {
        Some(agent) => agent == parents.agent,
        None => false,
    };
    matches!(parents.sandbox_status, SandboxStatus::Active)
        && parents.has_runtime
        && matches!(parents.workspace_status, WorkspaceStatus::Ready)
        && matches!(
            parents.worktree_status,
            WorktreeStatus::Creating | WorktreeStatus::Ready
        )
        && own_worktree
        && parents.agent_owner == parents.sandbox_owner
        && parents.worktree_owner == parents.sandbox_owner
        && parents.workspace_sandbox == parents.sandbox
        && parents.worktree_sandbox == parents.sandbox
        && parents.worktree_workspace == parents.workspace
}

// Rule — A Workspace starts an Agent only when it has the owner of its Sandbox and a resolved commit.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures starting_commit_rule(workspace_owner, sandbox_owner, resolved, owned)))]
pub fn owned_commit(workspace_owner: &str, sandbox_owner: &str, resolved: bool) -> bool {
    workspace_owner == sandbox_owner && resolved
}

// Rule — A parent without a lease has no fence. A lease has a readable fence that is not negative.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures parent_lease_rule(stored, fence)))]
pub fn parent_lease_fence(stored: ParentLease) -> Result<Option<u64>, ParentLeaseRefusal> {
    match stored {
        ParentLease::Absent => Ok(None),
        ParentLease::Fence(fence) => {
            if fence < 0 {
                Err(ParentLeaseRefusal::Negative)
            } else {
                Ok(Some(fence as u64))
            }
        }
        ParentLease::Unreadable => Err(ParentLeaseRefusal::Unreadable),
    }
}

// Rule — The parents are unchanged only with the same identity and the same commit, or no commit on both sides.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged => ensures parents_unchanged_rule(same_identity, held, claimed, unchanged)))]
pub fn parents_unchanged(same_identity: bool, held: Option<&str>, claimed: Option<&str>) -> bool {
    let same_commit = match (held, claimed) {
        (Some(held), Some(claimed)) => held == claimed,
        (None, None) => true,
        _ => false,
    };
    same_identity && same_commit
}

// Rule — A served receiver must have the asked Agent, member and epoch, and speak the current protocol. Without owned Agents no epoch is asked for.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures startup_receiver_rule(asked, served, protocol, named)))]
pub fn receiver_named(
    asked: &NamedReceiver<'_>,
    served: Option<(&NamedReceiver<'_>, u32)>,
    protocol: u32,
) -> bool {
    match served {
        None => asked.epoch.is_none(),
        Some((served, spoken)) => {
            let same_epoch = match (served.epoch, asked.epoch) {
                (Some(served), Some(asked)) => served == asked,
                _ => false,
            };
            served.agent == asked.agent
                && served.member == asked.member
                && same_epoch
                && spoken == protocol
        }
    }
}
