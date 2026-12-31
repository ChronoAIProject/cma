//! Worktree and Agent creation lineage and Workspace event acceptance.

use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitialWorktree<'a> {
    pub revision: u64,
    pub id: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub attached_agent: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitialAgent<'a> {
    pub revision: u64,
    pub last_seq: u64,
    pub id: &'a str,
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// Rule — Require initial revisions, an empty Agent log, shared lineage and reciprocal attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures initial_worktree_agent_rule(worktree, agent, accepted)))]
pub fn initial_worktree_agent_matches(
    worktree: &InitialWorktree<'_>,
    agent: &InitialAgent<'_>,
) -> bool {
    worktree.revision == 1
        && agent.revision == 1
        && agent.last_seq == 0
        && agent.worktree == worktree.id
        && agent.workspace == worktree.workspace
        && agent.sandbox == worktree.sandbox
        && agent.owner == worktree.owner
        && match worktree.attached_agent {
            Some(id) => id == agent.id,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FailureFields<'a> {
    pub class: &'a str,
    pub detail: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceFields<'a> {
    pub id: &'a str,
    pub status: &'a str,
    pub commit: Option<&'a str>,
    pub failure: Option<FailureFields<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceEvent<'a> {
    Ready {
        id: &'a str,
        commit: &'a str,
    },
    Failed {
        id: &'a str,
        failure: FailureFields<'a>,
    },
    Removed {
        id: &'a str,
    },
    Other,
}

/// Rule — Require the terminal event to match the Workspace identity, status and exact commit or failure.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_event_rule(workspace, event, accepted)))]
pub fn workspace_event_matches(
    workspace: &WorkspaceFields<'_>,
    event: &WorkspaceEvent<'_>,
) -> bool {
    match event {
        WorkspaceEvent::Ready { id, commit } => {
            workspace.status == "ready"
                && *id == workspace.id
                && match workspace.commit {
                    Some(stored) => stored == *commit,
                    None => false,
                }
        }
        WorkspaceEvent::Failed { id, failure } => {
            workspace.status == "failed"
                && *id == workspace.id
                && match &workspace.failure {
                    Some(stored) => {
                        stored.class == failure.class && stored.detail == failure.detail
                    }
                    None => false,
                }
        }
        WorkspaceEvent::Removed { id } => workspace.status == "removed" && *id == workspace.id,
        WorkspaceEvent::Other => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReadyWorkspace<'a> {
    pub status: WorkspaceStatus,
    pub owner: &'a str,
    pub sandbox_id: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadyWrite<'a> {
    Skip,
    Refuse,
    ReadParent { sandbox_id: &'a str },
}

/// Only a Ready transition from the original preparation may read the parent.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures workspace_ready_transition_rule(current, requested, next)))]
pub fn workspace_ready_transition<'a>(
    current: &ReadyWorkspace<'a>,
    requested: &ReadyWorkspace<'_>,
) -> ReadyWrite<'a> {
    if !matches!(requested.status, WorkspaceStatus::Ready) {
        ReadyWrite::Skip
    } else if !matches!(current.status, WorkspaceStatus::Preparing)
        || current.owner != requested.owner
        || current.sandbox_id != requested.sandbox_id
    {
        ReadyWrite::Refuse
    } else {
        ReadyWrite::ReadParent {
            sandbox_id: current.sandbox_id,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadyParent {
    Refuse,
    Active,
    CheckBootstrap,
}

/// Refuse foreign ownership before considering the existing provisioning exception.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures workspace_ready_parent_rule(owner, parent_owner, status, next)))]
pub fn workspace_ready_parent(
    owner: &str,
    parent_owner: &str,
    status: SandboxStatus,
) -> ReadyParent {
    if owner != parent_owner {
        ReadyParent::Refuse
    } else if matches!(status, SandboxStatus::Active) {
        ReadyParent::Active
    } else {
        ReadyParent::CheckBootstrap
    }
}
