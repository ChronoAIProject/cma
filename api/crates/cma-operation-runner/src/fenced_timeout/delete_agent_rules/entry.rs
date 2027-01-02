//! Qualify the Agent and slot before a Delete worker reads its parents.

use cma_sandbox_domain::{lease::OpExecPhase, status::AgentStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("entry_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteWorkerScope<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub status: AgentStatus,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteWorkerAgent<'a, A> {
    pub agent: &'a A,
    pub scope: DeleteWorkerScope<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteWorkerSlot<'a> {
    pub agent: &'a str,
    pub fence: u64,
    pub runtime: &'a str,
    pub boot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteWorkerEntry<'a, A> {
    Superseded,
    MismatchedProof,
    Inspect {
        agent: &'a A,
        slot: DeleteWorkerSlot<'a>,
    },
}

/// Rule — Refuse a changed Agent before checking the exact executing slot
/// claim. Only the original Agent and slot can reach parent inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_worker_entry_result(expected, observed, requested_slot, writer_fence, phase, slot, result),
))]
pub fn delete_worker_entry<'a, A>(
    expected: DeleteWorkerScope<'a>,
    observed: Option<DeleteWorkerAgent<'a, A>>,
    requested_slot: &str,
    writer_fence: u64,
    phase: OpExecPhase,
    slot: Option<DeleteWorkerSlot<'a>>,
) -> DeleteWorkerEntry<'a, A> {
    let Some(observed) = observed else {
        return DeleteWorkerEntry::Superseded;
    };
    let scope = observed.scope;
    if scope.owner != expected.owner
        || scope.sandbox != expected.sandbox
        || scope.workspace != expected.workspace
        || scope.worktree != expected.worktree
        || !matches!(scope.status, AgentStatus::Deleting)
        || !matches!(expected.status, AgentStatus::Deleting)
    {
        return DeleteWorkerEntry::Superseded;
    }
    let Some(slot) = slot else {
        return DeleteWorkerEntry::MismatchedProof;
    };
    if slot.agent != requested_slot
        || slot.fence != writer_fence
        || !matches!(phase, OpExecPhase::Executing)
    {
        return DeleteWorkerEntry::MismatchedProof;
    }
    DeleteWorkerEntry::Inspect {
        agent: observed.agent,
        slot,
    }
}
