//! Worktree and Agent creation lineage and Workspace event acceptance.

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
