//! Decide below which parents a worker publication may be stored.

use cma_kit_mongo::guarded::TransitionOutcome;
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How the worker judged the parents that it read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JudgedLineage {
    Authorized,
    Rejected { workspace_foreign: bool },
}

/// Whose Workspace must still be stored at the publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceOwner {
    Own,
    Foreign,
}

/// A failure with everything that it says.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NamedFailure<'a> {
    pub class: &'a str,
    pub detail: &'a str,
}

/// The publication of a startup that its parents refused.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RefusedStartup<'a> {
    pub current: AgentStatus,
    pub next: AgentStatus,
    pub starts: bool,
    pub debts: usize,
    /// The failure of the only log.
    pub logged: Option<NamedFailure<'a>>,
    /// The failure that the Agent keeps.
    pub kept: Option<NamedFailure<'a>>,
}

/// The publications that may be rebuilt against newer parents.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RebuiltStep<'a> {
    pub lineage: JudgedLineage,
    pub base_commit: &'a str,
    pub untouched: bool,
    pub binds: bool,
    pub waits: bool,
    pub current: AgentStatus,
    pub next: AgentStatus,
    pub restarts: bool,
}

// Rule — A lineage is refused only by the failure of a numbered startup without debt, whose only log names the invalid lineage that its Agent keeps with the same class and detail.
#[cfg_attr(verus_keep_ghost, verus_spec(refuses => ensures refused_startup_rule(step, refuses)))]
pub fn refuses_lineage(step: &RefusedStartup<'_>) -> bool {
    let named = match (step.logged, step.kept) {
        (Some(logged), Some(kept)) => {
            logged.class == "agent_lineage_invalid"
                && kept.class == logged.class
                && kept.detail == logged.detail
        }
        _ => false,
    };
    matches!(step.current, AgentStatus::Starting)
        && matches!(step.next, AgentStatus::Failed)
        && step.starts
        && step.debts == 0
        && named
}

// Rule — An authorized lineage has its own Workspace. A rejected one is published only as its refusal, below the Workspace that was read.
#[cfg_attr(verus_keep_ghost, verus_spec(owner => ensures publication_owner_rule(lineage, refuses, owner)))]
pub fn workspace_owner(lineage: JudgedLineage, refuses: bool) -> Option<WorkspaceOwner> {
    match lineage {
        JudgedLineage::Authorized => Some(WorkspaceOwner::Own),
        JudgedLineage::Rejected { workspace_foreign } => {
            if !refuses {
                None
            } else if workspace_foreign {
                Some(WorkspaceOwner::Foreign)
            } else {
                Some(WorkspaceOwner::Own)
            }
        }
    }
}

// Rule — Only an authorized publication is rebuilt: one that binds or awaits the Workspace of an untouched startup, or the numbered end of a Restart.
#[cfg_attr(verus_keep_ghost, verus_spec(rebuilt => ensures rebuilt_publication_rule(step, rebuilt)))]
pub fn may_be_rebuilt(step: &RebuiltStep<'_>) -> bool {
    let waited = step.base_commit == "" && step.untouched && (step.binds || step.waits);
    let restarted = matches!(step.current, AgentStatus::Restarting)
        && matches!(step.next, AgentStatus::Ready)
        && step.restarts;
    matches!(step.lineage, JudgedLineage::Authorized) && (waited || restarted)
}

// Rule — A parent that did not match is newer only when a rebuild is possible and a later revision was found.
#[cfg_attr(verus_keep_ghost, verus_spec(newer => ensures newer_parent_rule(rebuilt, found, newer)))]
pub fn parent_is_newer(rebuilt: bool, found: bool) -> bool {
    rebuilt && found
}

// Rule — An observed Open is published only over the Sandbox, the Workspace and the Worktree that it observed.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures observed_open_parents_rule(sandbox, workspace, worktree, same)))]
pub fn open_parents_unchanged(sandbox: bool, workspace: bool, worktree: bool) -> bool {
    sandbox && workspace && worktree
}

// Rule — The lease of a startup is settled only by a write that was applied.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures settled_startup_lease_rule(outcome, settled)))]
pub fn lease_settled(outcome: TransitionOutcome) -> bool {
    matches!(outcome, TransitionOutcome::Applied)
}
