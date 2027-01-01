//! Decide whether a stored row proves the settled Delete of its Agent, and which parents belong to it.
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::AgentStatus,
    OpExecPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::{
    agent_control_receipt::rules::ControlSubject, delete_publication::finality_shape::FinalityShape,
};

/// The owner and lineage columns of a stored row. A field of another type is absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredSubject<'a> {
    pub agent: Option<&'a str>,
    pub worktree: Option<&'a str>,
    pub workspace: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub owner: Option<&'a str>,
}

/// The stored record of the last settled operation. A field of another type is absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SettledOperation<'a> {
    pub operation: Option<&'a str>,
    pub fence: Option<i64>,
    pub generation: Option<i64>,
}

/// The operation that a row still holds, the one that settled last and the stored revision.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeleteOperation<'a> {
    pub lease: LeaseObservation<'a>,
    pub settled: SettledOperation<'a>,
    pub revision: Option<i64>,
}

/// The reply of the runtime to the removal of one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PurgeReply<'a> {
    pub fence: u64,
    pub slot: &'a str,
    pub operation: &'a str,
}

/// What the work record of an Agent retains of its effects. An absent list is not empty.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EffectJournal<'a, O> {
    pub original_open: Option<&'a O>,
    pub recoveries: usize,
    pub cleanup_not_before: Option<&'a str>,
    pub restart_order: Option<u64>,
    pub receipts: Option<usize>,
    pub debts: Option<usize>,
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

/// The retained reservation of a failed startup. A field of another type is absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupReservation<'a> {
    pub write_fence: Option<i64>,
    pub operation: Option<&'a str>,
    pub authority: Option<i64>,
}

/// The fence that the runtime holds after a failed startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupAuthority {
    Absent,
    Held(u64),
    Conflict,
    OutOfRange,
}

// Rule — A stored text is this one only when it is present and equal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_text_rule(stored, text, result)))]
pub fn stored_text(stored: Option<&str>, text: &str) -> bool {
    match stored {
        Some(stored) => stored == text,
        None => false,
    }
}

// Rule — A stored number is this one only when it is present and equal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_number_rule(stored, number, result)))]
pub fn stored_number(stored: Option<i64>, number: u64) -> bool {
    match stored {
        Some(stored) => stored >= 0 && stored as u64 == number,
        None => false,
    }
}

// Rule — A Delete is over only for a deleted Agent with a readable time, in the row of the same Agent, owner and parents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deleted_row_rule(status, deleted, row, agent, result)))]
pub fn deleted_row(
    status: AgentStatus,
    deleted: Option<u64>,
    row: &StoredSubject<'_>,
    agent: &ControlSubject<'_>,
) -> bool {
    matches!(status, AgentStatus::Deleted)
        && deleted.is_some()
        && stored_text(row.agent, agent.agent)
        && stored_text(row.owner, agent.owner)
        && stored_text(row.sandbox, agent.sandbox)
        && stored_text(row.workspace, agent.workspace)
        && stored_text(row.worktree, agent.worktree)
}

// Rule — The settled operation is the named Delete that the row still holds, at its fence and at the revision of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delete_operation_rule(lease, settled, stored_revision, revision, result)))]
pub fn delete_operation_settled(
    lease: &LeaseObservation<'_>,
    settled: &SettledOperation<'_>,
    stored_revision: Option<i64>,
    revision: u64,
) -> bool {
    matches!(lease.kind, MajorOpKind::DeleteAgent)
        && matches!(lease.phase, OpExecPhase::Executing)
        && !lease.id.is_empty()
        && lease.origin > 0
        && lease.origin <= lease.fence
        && stored_number(stored_revision, revision)
        && stored_text(settled.operation, lease.id)
        && stored_number(settled.fence, lease.fence)
        && stored_number(settled.generation, revision)
}

// Rule — An undispatched Delete needs an Agent that never opened, an offline one is proved by its form, and every other one needs the reply of the runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires unopened.requires(()), purged.requires(()),
        forall |yes: bool| !(#[trigger] unopened.ensures((), yes) && unopened.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] purged.ensures((), yes) && purged.ensures((), !yes)),
    ensures finality_proved_rule(shape, unopened, purged, result),
))]
pub fn finality_proved<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    shape: FinalityShape,
    unopened: F,
    purged: G,
) -> bool {
    match shape {
        FinalityShape::Undispatched => unopened(),
        FinalityShape::Offline => true,
        FinalityShape::Provider => purged(),
        FinalityShape::Refused => false,
    }
}

// Rule — A reply proves the removal only of this Agent, under this fence and this effect key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures purge_reply_rule(reply, fence, agent, key, result)))]
pub fn purge_proved(reply: Option<&PurgeReply<'_>>, fence: u64, agent: &str, key: &str) -> bool {
    match reply {
        Some(reply) => reply.fence == fence && reply.slot == agent && reply.operation == key,
        None => false,
    }
}

// Rule — A row holds no witness only when none of the named fields is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |i: int| 0 <= i < names.len() ==> stored.requires((#[trigger] names@[i],)),
        forall |i: int, yes: bool| 0 <= i < names.len() ==> !(#[trigger] stored.ensures((names@[i],), yes) && stored.ensures((names@[i],), !yes)),
    ensures no_witness_rule(names, stored, result),
))]
pub fn no_witness<F: Fn(&'static str) -> bool>(names: &[&'static str], stored: F) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall |i: int| 0 <= i < names.len() ==> stored.requires((#[trigger] names@[i],)),
            forall |i: int| 0 <= i < index ==> stored.ensures((#[trigger] names@[i],), false),
        decreases names.len() - index,
    ))]
    while index < names.len() {
        if stored(names[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A journal is empty without an open, a recovery, a cleanup time or a restart order, and with both lists stored and empty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_journal_rule(journal, result)))]
pub fn journal_empty<O>(journal: &EffectJournal<'_, O>) -> bool {
    journal.original_open.is_none()
        && journal.recoveries == 0
        && journal.cleanup_not_before.is_none()
        && journal.restart_order.is_none()
        && matches!(journal.receipts, Some(0))
        && matches!(journal.debts, Some(0))
}

// Rule — A row keeps no effect only with an empty journal and without any named witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |i: int| 0 <= i < names.len() ==> stored.requires((#[trigger] names@[i],)),
        forall |i: int, yes: bool| 0 <= i < names.len() ==> !(#[trigger] stored.ensures((names@[i],), yes) && stored.ensures((names@[i],), !yes)),
    ensures lineage_effect_rule(journal, names, stored, result),
))]
pub fn no_effect_kept<O, F: Fn(&'static str) -> bool>(
    journal: &EffectJournal<'_, O>,
    names: &[&'static str],
    stored: F,
) -> bool {
    journal_empty(journal) && no_witness(names, stored)
}

// Rule — Two proofs are both needed, and the second one is asked only after the first one holds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires second.requires(()), forall |yes: bool| !(#[trigger] second.ensures((), yes) && second.ensures((), !yes)),
    ensures lineage_both_rule(first, second, result),
))]
pub fn both_proved<F: FnOnce() -> bool>(first: bool, second: F) -> bool {
    first && second()
}

// Rule — A Delete is settled only when its operation is settled and its finality is proved. The finality is read only after the operation matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires shape.requires(()), unopened.requires(()), purged.requires(()),
        forall |yes: bool| !(#[trigger] unopened.ensures((), yes) && unopened.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] purged.ensures((), yes) && purged.ensures((), !yes)),
        forall |one: FinalityShape, two: FinalityShape| #[trigger] shape.ensures((), one) && #[trigger] shape.ensures((), two) ==> one == two,
    ensures lineage_delete_rule(operation, revision, shape, unopened, purged, result),
))]
pub fn delete_proved<S: FnOnce() -> FinalityShape, F: FnOnce() -> bool, G: FnOnce() -> bool>(
    operation: &DeleteOperation<'_>,
    revision: u64,
    shape: S,
    unopened: F,
    purged: G,
) -> bool {
    delete_operation_settled(
        &operation.lease,
        &operation.settled,
        operation.revision,
        revision,
    ) && finality_proved(shape(), unopened, purged)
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

// Rule — A failed startup of the previous fence hands on its higher fence, but only while it is the settled operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_authority_rule(reservation, previous, settled, result)))]
pub fn startup_authority(
    reservation: Option<&StartupReservation<'_>>,
    previous: u64,
    settled: Option<&SettledOperation<'_>>,
) -> StartupAuthority {
    let Some(reservation) = reservation else {
        return StartupAuthority::Absent;
    };
    if previous > i64::MAX as u64 {
        return StartupAuthority::OutOfRange;
    }
    if !stored_number(reservation.write_fence, previous) {
        return StartupAuthority::Absent;
    }
    match (settled, reservation.operation, reservation.authority) {
        (Some(settled), Some(operation), Some(authority))
            if stored_text(settled.operation, operation)
                && stored_number(settled.fence, previous)
                && authority >= 0 =>
        {
            StartupAuthority::Held(authority as u64)
        }
        _ => StartupAuthority::Conflict,
    }
}

// Rule — The Agent runs this Stop only when it holds an operation of that kind with the same ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures running_stop_rule(lease, operation, result)))]
pub fn running_stop(lease: Option<&LeaseObservation<'_>>, operation: &str) -> bool {
    match lease {
        Some(lease) => matches!(lease.kind, MajorOpKind::StopAgent) && lease.id == operation,
        None => false,
    }
}
