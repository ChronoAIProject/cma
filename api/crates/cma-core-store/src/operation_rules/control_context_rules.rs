//! Identity, checkout and read-order decisions before a claimed Agent control.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_context_rules_spec.rs");

/// The stored row and lineage that one receipt or Agent names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ControlSubject<'a> {
    pub agent: &'a str,
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// Why a control does not reach its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetRefusal {
    Identity,
    Owner,
    Counters,
    Lineage,
}

/// The identity of the Worktree that was read for one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WorktreeRow<'a> {
    pub id: &'a str,
    pub agent: Option<&'a str>,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// The parents that were read for one Agent: a Workspace with its Sandbox and owner, and a Sandbox with its owner.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ParentRows<'a> {
    pub worktree: WorktreeRow<'a>,
    pub workspace: (&'a str, &'a str, &'a str),
    pub sandbox: (&'a str, &'a str),
}

// Rule — A stored text is this one only when it is present and equal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_text_rule(stored, text, result)))]
pub fn stored_text(stored: Option<&str>, text: &str) -> bool {
    match stored {
        Some(stored) => stored == text,
        None => false,
    }
}

// Rule — A control is refused for another identity first, then for another owner, an unset revision or work fence, and another lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures target_refusal_rule(agent, counters, target, result)))]
pub fn target_refusal(
    agent: &ControlSubject<'_>,
    counters: (u64, u64),
    target: &ControlSubject<'_>,
) -> Option<TargetRefusal> {
    if agent.agent != target.agent {
        Some(TargetRefusal::Identity)
    } else if agent.owner != target.owner {
        Some(TargetRefusal::Owner)
    } else if counters.0 == 0 || counters.1 == 0 {
        Some(TargetRefusal::Counters)
    } else if agent.worktree != target.worktree
        || agent.workspace != target.workspace
        || agent.sandbox != target.sandbox
    {
        Some(TargetRefusal::Lineage)
    } else {
        None
    }
}

// Rule — Every parent has the identity that the Agent names, the same owner and the same parents above it, and the Worktree names the Agent back.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_lineage_rule(agent, parents, result)))]
pub fn parents_match(agent: &ControlSubject<'_>, parents: &ParentRows<'_>) -> bool {
    parents.worktree.id == agent.worktree
        && stored_text(parents.worktree.agent, agent.agent)
        && parents.worktree.workspace == agent.workspace
        && parents.worktree.sandbox == agent.sandbox
        && parents.worktree.owner == agent.owner
        && parents.workspace.0 == agent.workspace
        && parents.workspace.1 == agent.sandbox
        && parents.workspace.2 == agent.owner
        && parents.sandbox.0 == agent.sandbox
        && parents.sandbox.1 == agent.owner
}

// Rule — A receipt belongs to the Agent of the same lineage and owner, at its revision or an earlier one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_subject_rule(target, agent, scheduled, revision, result)))]
pub fn receipt_subject_matches(
    target: &ControlSubject<'_>,
    agent: &ControlSubject<'_>,
    scheduled: i64,
    revision: u64,
) -> bool {
    target.agent == agent.agent
        && target.worktree == agent.worktree
        && target.workspace == agent.workspace
        && target.sandbox == agent.sandbox
        && target.owner == agent.owner
        && scheduled >= 0
        && scheduled as u64 <= revision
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
            branch@ == checkout.branch.spec_bytes(),
            prefix@ == checkout.legacy_branch.spec_bytes(),
            prefix@.len() + 1 <= index <= branch@.len(),
            branch@.len() == prefix@.len() + suffix,
            forall |i: int| prefix@.len() < i < index ==> control_branch_hex(#[trigger] branch@[i]),
            decreases branch@.len() - index,
        ))]
        while index < branch.len() {
            let byte = branch[index];
            if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let bad = index as int;
                    assert(prefix@.len() < bad < branch@.len());
                    assert(!control_branch_hex(branch@[bad]));
                    assert(!control_worker_checkout_result(checkout, true)) by {
                        if control_worker_checkout_result(checkout, true) {
                            assert(control_branch_hex(branch@[bad]));
                        }
                    }
                }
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
