//! Identity, checkout and read-order decisions before a claimed Agent control.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_context_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ControlIdentity<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ControlTargetCheck {
    WrongKey,
    NotFound,
    InvalidCounter,
    Conflict,
    Exact,
}

// Rule — Refuse the wrong key before checking owner. Conceal foreign owners before checking counters and parent IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_target_result(stored, requested, revision, next_fence, result)))]
pub fn control_target(
    stored: ControlIdentity<'_>,
    requested: ControlIdentity<'_>,
    revision: u64,
    next_fence: u64,
) -> ControlTargetCheck {
    use ControlTargetCheck::*;
    if stored.agent != requested.agent {
        WrongKey
    } else if stored.owner != requested.owner {
        NotFound
    } else if revision == 0 || next_fence == 0 {
        InvalidCounter
    } else if stored.worktree != requested.worktree
        || stored.workspace != requested.workspace
        || stored.sandbox != requested.sandbox
    {
        Conflict
    } else {
        Exact
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ControlParents<'a> {
    pub worktree: &'a str,
    pub worktree_agent: Option<&'a str>,
    pub worktree_owner: &'a str,
    pub worktree_workspace: &'a str,
    pub worktree_sandbox: &'a str,
    pub workspace: &'a str,
    pub workspace_owner: &'a str,
    pub workspace_sandbox: &'a str,
    pub sandbox: &'a str,
    pub sandbox_owner: &'a str,
}

// Rule — The Worktree, Workspace and Sandbox name the same Agent, owner and parent graph as the Agent row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_parent_links_result(agent, parents, result)))]
pub fn control_parent_links(agent: ControlIdentity<'_>, parents: ControlParents<'_>) -> bool {
    parents.worktree == agent.worktree
        && matches!(parents.worktree_agent, Some(id) if id == agent.agent)
        && parents.worktree_owner == agent.owner
        && parents.worktree_workspace == agent.workspace
        && parents.worktree_sandbox == agent.sandbox
        && parents.workspace == agent.workspace
        && parents.workspace_owner == agent.owner
        && parents.workspace_sandbox == agent.sandbox
        && parents.sandbox == agent.sandbox
        && parents.sandbox_owner == agent.owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerParentFailure<E> {
    Missing,
    Read(E),
}

// Rule — Of the joined outcomes, return the first failed or missing parent in Sandbox, Workspace, Worktree order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_worker_parent_reads_result(sandbox, workspace, worktree, result)))]
pub fn worker_parent_reads<S, W, T, E>(
    sandbox: Result<Option<S>, E>,
    workspace: Result<Option<W>, E>,
    worktree: Result<Option<T>, E>,
) -> Result<(S, W, T), WorkerParentFailure<E>> {
    use WorkerParentFailure::*;
    let sandbox = match sandbox {
        Ok(Some(value)) => value,
        Ok(None) => return Err(Missing),
        Err(error) => return Err(Read(error)),
    };
    let workspace = match workspace {
        Ok(Some(value)) => value,
        Ok(None) => return Err(Missing),
        Err(error) => return Err(Read(error)),
    };
    let worktree = match worktree {
        Ok(Some(value)) => value,
        Ok(None) => return Err(Missing),
        Err(error) => return Err(Read(error)),
    };
    Ok((sandbox, workspace, worktree))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ControlCheckout<'a> {
    pub path: &'a str,
    pub canonical_path: &'a str,
    pub branch: &'a str,
    pub legacy_branch: &'a str,
    pub resolved_commit: Option<&'a str>,
    pub base_commit: &'a str,
    pub agent_origin: Option<&'a str>,
    pub sandbox_origin: Option<&'a str>,
    pub no_runtime_effects: bool,
}

// Rule — Require the canonical checkout and its historical or numbered branch. Match the base commit, except for an empty unused checkout under the same lifecycle operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_worker_checkout_result(checkout, result)))]
pub fn worker_checkout(checkout: ControlCheckout<'_>) -> bool {
    if checkout.path != checkout.canonical_path {
        return false;
    }
    let branch = checkout.branch.as_bytes();
    let prefix = checkout.legacy_branch.as_bytes();
    if !branch.starts_with(prefix) {
        return false;
    }
    let suffix = branch.len() - prefix.len();
    if suffix != 0 {
        if suffix != 65 || branch[prefix.len()] != b'-' {
            return false;
        }
        let mut index = prefix.len() + 1;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            suffix == 65,
            prefix@.len() + 1 <= index <= branch@.len(),
            branch@.len() == prefix@.len() + suffix,
            forall |i: int| prefix@.len() < i < index ==> control_branch_hex(#[trigger] branch@[i]),
            decreases branch@.len() - index,
        ))]
        while index < branch.len() {
            let byte = branch[index];
            if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
                return false;
            }
            index += 1;
        }
    }
    matches!(checkout.resolved_commit, Some(commit) if commit == checkout.base_commit)
        || (checkout.base_commit.is_empty()
            && checkout.no_runtime_effects
            && matches!((checkout.agent_origin, checkout.sandbox_origin),
                (Some(agent), Some(sandbox)) if agent == sandbox))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerContextHold {
    CheckRestoredConnection,
    RuntimeUpdate,
    Checkpoint,
    Ready,
}

// Rule — A rotating Sandbox checks its restored connection before the checkpoint hold. Either pending writer blocks inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_worker_context_hold_result(status, restored, checkpoint, result)))]
pub fn worker_context_hold(
    status: SandboxStatus,
    restored: Option<bool>,
    checkpoint: bool,
) -> WorkerContextHold {
    use WorkerContextHold::*;
    if matches!(status, SandboxStatus::Rotating) {
        match restored {
            None => return CheckRestoredConnection,
            Some(false) => return RuntimeUpdate,
            Some(true) => {}
        }
    }
    if checkpoint {
        Checkpoint
    } else {
        Ready
    }
}
