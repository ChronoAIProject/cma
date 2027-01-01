//! Decide who may advance a Workspace removal, what it locks and which child controls follow.

use crate::worktrees::rules::cas_matched_one;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The operation of a claimed Workspace beside the Sandbox that was read for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CascadeParent<'a> {
    pub kind: MajorOpKind,
    pub status: SandboxStatus,
    pub sandbox: &'a str,
    pub claimed_sandbox: &'a str,
    pub owner: &'a str,
    pub claimed_owner: &'a str,
}

// Rule — Only the removal of a Workspace advances its children, and only under its own Active Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures cascade_parent_rule(parent, allowed)))]
pub fn removal_may_cascade(parent: CascadeParent<'_>) -> bool {
    matches!(parent.kind, MajorOpKind::RemoveWorkspace)
        && matches!(parent.status, SandboxStatus::Active)
        && parent.sandbox == parent.claimed_sandbox
        && parent.owner == parent.claimed_owner
}

/// What the stored Workspace must still show in the phase of its removal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhaseGuard {
    /// The server clock is before the deadline of the operation.
    DeadlineIsAhead,
    /// The runtime effect of the operation is pinned.
    TargetIsPinned,
}

/// The stored name of a phase and its guard.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PhaseProof {
    pub stored: &'static str,
    pub guard: PhaseGuard,
}

// Rule — An executing removal must be before its deadline. A rollback has no deadline, but it needs its pinned effect.
#[cfg_attr(verus_keep_ghost, verus_spec(proof => ensures cascade_phase_rule(phase, proof)))]
pub fn phase_proof(phase: OpExecPhase) -> PhaseProof {
    match phase {
        OpExecPhase::Executing => PhaseProof {
            stored: "executing",
            guard: PhaseGuard::DeadlineIsAhead,
        },
        OpExecPhase::FencingRollback => PhaseProof {
            stored: "fencing_rollback",
            guard: PhaseGuard::TargetIsPinned,
        },
    }
}

// Rule — Only a rollback that still fences its effect keeps the children waiting.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures cascade_rollback_rule(phase, waits)))]
pub fn rollback_is_fencing(phase: OpExecPhase) -> bool {
    match phase {
        OpExecPhase::Executing => false,
        OpExecPhase::FencingRollback => true,
    }
}

/// One condition on the stored Workspace whose removal advances.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CustodyTerm {
    Revision,
    Status(&'static str),
    Kind(&'static str),
    Operation,
    Fence,
    Member,
    Phase,
    Deadline,
}

// Rule — A removal advances only on the row of its own numbered operation, at the revision that was claimed.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures cascade_custody_rule(terms)))]
pub fn cascade_custody_terms() -> [CustodyTerm; 8] {
    [
        CustodyTerm::Revision,
        CustodyTerm::Status("removing"),
        CustodyTerm::Kind("remove_workspace"),
        CustodyTerm::Operation,
        CustodyTerm::Fence,
        CustodyTerm::Member,
        CustodyTerm::Phase,
        CustodyTerm::Deadline,
    ]
}

/// One condition on the stored Sandbox of a removal that advances.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParentTerm {
    Id,
    Owner,
    Status(&'static str),
    Revision,
    /// The row has no field of this name.
    Absent(&'static str),
    /// The field is missing or null.
    Unset(&'static str),
}

// Rule — The Sandbox must be Active at the revision that was read, without ledger maintenance and without a checkpoint capture.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures cascade_sandbox_rule(terms)))]
pub fn cascade_parent_terms() -> [ParentTerm; 6] {
    [
        ParentTerm::Id,
        ParentTerm::Owner,
        ParentTerm::Status("active"),
        ParentTerm::Revision,
        ParentTerm::Absent("ledger_maintenance"),
        ParentTerm::Unset("record.lifecycle.checkpoint_capture"),
    ]
}

// Rule — The stored operation must have the same originating fence as the claimed one.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures cascade_origin_rule(stored, claimed, same)))]
pub fn origin_is_unchanged(stored: u64, claimed: u64) -> bool {
    stored == claimed
}

// Rule — The children advance only when the fence has reached exactly one Sandbox and exactly one Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(locked => ensures cascade_lock_rule(sandboxes, workspaces, locked)))]
pub fn parents_are_locked(sandboxes: u64, workspaces: u64) -> bool {
    cas_matched_one(sandboxes) && cas_matched_one(workspaces)
}

// Rule — A page with fewer rows than the limit is the last one.
#[cfg_attr(verus_keep_ghost, verus_spec(more => ensures cascade_page_rule(read, limit, more)))]
pub fn another_page_follows(read: usize, limit: u16) -> bool {
    read == limit as usize
}

/// The next control of one child Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChildControl {
    /// The child needs no control now.
    Nothing,
    Stop,
    Delete,
    /// The aggregate named an operation that is no control of a child.
    Refuse,
}

// Rule — Under an Active Sandbox a control that has begun is repeated. Otherwise the operation of the aggregate decides, and only Stop and Delete are controls.
#[cfg_attr(verus_keep_ghost, verus_spec(control => ensures cascade_child_rule(parent, child, selected, control)))]
pub fn child_control(
    parent: SandboxStatus,
    child: AgentStatus,
    selected: Option<MajorOpKind>,
) -> ChildControl {
    match (parent, child) {
        (SandboxStatus::Active, AgentStatus::Stopping) => ChildControl::Stop,
        (SandboxStatus::Active, AgentStatus::Deleting) => ChildControl::Delete,
        _ => match selected {
            None => ChildControl::Nothing,
            Some(MajorOpKind::StopAgent) => ChildControl::Stop,
            Some(MajorOpKind::DeleteAgent) => ChildControl::Delete,
            Some(_) => ChildControl::Refuse,
        },
    }
}

/// Why one attempt of the transaction ended before its commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttemptFailure {
    /// The records refused the step.
    Refused,
    /// The driver reported an error.
    Driver { transient: bool },
}

// Rule — Only a transient driver error is repeated. A refusal and every other error end the step.
#[cfg_attr(verus_keep_ghost, verus_spec(again => ensures cascade_attempt_rule(failure, again)))]
pub fn attempt_is_repeated(failure: AttemptFailure) -> bool {
    matches!(failure, AttemptFailure::Driver { transient: true })
}
