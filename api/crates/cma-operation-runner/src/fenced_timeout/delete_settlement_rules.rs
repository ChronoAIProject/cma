//! Apply the Delete claim to its original lease and validate memory publication.

use cma_sandbox_domain::{
    lease::{
        ActiveOpLease, LeaseObservation, MajorOpKind, OpExecPhase, startup_custody::same_lease,
    },
    status::{AgentStatus, WorktreeStatus},
};

use super::delete_agent_rules::{DeleteClaimStore, DeleteCustodyAction, delete_claim_custody};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delete_settlement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteLeaseWrite<'a> {
    Assign {
        retained: &'a ActiveOpLease,
        member: String,
        expires_ms: i64,
    },
    Replace(ActiveOpLease),
    Hold,
    Invalid,
}

// Rule — Apply the exact Delete custody decision to the retained lease. First assignment writes only the member and expiry. Established custody uses the existing renewal, reacquisition or takeover lease.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures agent_delete_lease_write_rule(store, incumbent, member@, now_ms, duration_ms, write)))]
pub fn delete_lease_write<'a>(
    store: DeleteClaimStore,
    incumbent: &'a ActiveOpLease,
    member: String,
    now_ms: i64,
    duration_ms: i64,
) -> DeleteLeaseWrite<'a> {
    let observation = incumbent.observe();
    let action = delete_claim_custody(store, &observation, member.as_str(), now_ms, duration_ms);
    let replacement = match action {
        DeleteCustodyAction::Start { expires_ms } => {
            return DeleteLeaseWrite::Assign {
                retained: incumbent,
                member,
                expires_ms,
            };
        }
        DeleteCustodyAction::Renew => incumbent.renew(now_ms),
        DeleteCustodyAction::Reacquire => incumbent.reacquire_expired(now_ms),
        DeleteCustodyAction::TakeOver => incumbent.take_over(member, now_ms),
        DeleteCustodyAction::Hold => return DeleteLeaseWrite::Hold,
        DeleteCustodyAction::Invalid => return DeleteLeaseWrite::Invalid,
    };
    match replacement {
        Some(lease) => DeleteLeaseWrite::Replace(lease),
        None => DeleteLeaseWrite::Hold,
    }
}

// Rule — A matching, ready memory Delete is claimable at its lease end, or on unassigned executing custody with its original fence.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures agent_delete_memory_due_rule(status, fence, ready, lease, now, now_ms, due)))]
pub fn delete_memory_due(
    status: AgentStatus,
    fence: u64,
    ready: &str,
    lease: &LeaseObservation<'_>,
    now: &str,
    now_ms: i64,
) -> bool {
    matches!(status, AgentStatus::Deleting)
        && matches!(lease.kind, MajorOpKind::DeleteAgent)
        && lease.fence == fence
        && fence > 0
        && !crate::writer::numbered_expiry_first(ready.as_bytes(), now.as_bytes())
        && if lease.owner == "unclaimed" {
            matches!(lease.phase, OpExecPhase::Executing) && lease.origin == fence
        } else {
            lease.until_ms <= now_ms
        }
}

/// Agent and Worktree identities read under the same memory lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteMemoryLineage<'a> {
    pub agent: Option<&'a str>,
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// The persisted Agent state and the mutation's requested custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteMemoryCustody<'a> {
    pub recorded_seq: u64,
    pub actual_seq: u64,
    pub appended: Option<u64>,
    pub updated: Option<u64>,
    pub status: AgentStatus,
    pub revision: u64,
    pub expected_revision: u64,
    pub fence: u64,
    pub recorded_fence: u64,
    pub holder: &'a str,
    pub expected: DeleteMemoryLineage<'a>,
    pub worktree: DeleteMemoryLineage<'a>,
    pub worktree_revision: u64,
    pub lease: Option<&'a ActiveOpLease>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeleteMemoryRefusal {
    Sequence,
    Conflict,
}

// Rule — Refuse a mismatched log tail first. Accept only the persisted executing Delete lease for the same Agent, Worktree, owner and current fence at the publication time; lease end is exclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures agent_delete_memory_custody_rule(custody, lease)))]
pub fn delete_memory_custody(
    custody: DeleteMemoryCustody<'_>,
) -> Result<&ActiveOpLease, DeleteMemoryRefusal> {
    if custody.recorded_seq != custody.actual_seq {
        return Err(DeleteMemoryRefusal::Sequence);
    }
    let Some(at) = custody.appended else {
        return Err(DeleteMemoryRefusal::Conflict);
    };
    if at > (i64::MAX / 1_000) as u64 {
        return Err(DeleteMemoryRefusal::Conflict);
    }
    if !matches!(custody.status, AgentStatus::Deleting)
        || custody.revision != custody.expected_revision
        || !matches!(custody.updated, Some(updated) if updated <= at)
        || custody.fence == 0
        || custody.recorded_fence != custody.fence
        || custody.worktree_revision == 0
        || custody.worktree.worktree != custody.expected.worktree
        || custody.worktree.workspace != custody.expected.workspace
        || custody.worktree.sandbox != custody.expected.sandbox
        || custody.worktree.owner != custody.expected.owner
        || !matches!((custody.worktree.agent, custody.expected.agent),
            (Some(observed), Some(expected)) if observed == expected)
    {
        return Err(DeleteMemoryRefusal::Conflict);
    }
    let Some(lease) = custody.lease else {
        return Err(DeleteMemoryRefusal::Conflict);
    };
    let observed = lease.observe();
    if matches!(observed.kind, MajorOpKind::DeleteAgent)
        && matches!(observed.phase, OpExecPhase::Executing)
        && observed.fence == custody.fence
        && observed.owner == custody.holder
        && at as i64 * 1_000 < observed.until_ms
    {
        Ok(lease)
    } else {
        Err(DeleteMemoryRefusal::Conflict)
    }
}

/// The actual receipt identities and the retained turn under the memory lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeleteMemoryReceipt<'a> {
    pub authority_fence: u64,
    pub slot: &'a str,
    pub operation: &'a str,
    pub active_turn: Option<u64>,
}

// Rule — Memory can publish only the purge receipt of the exact held fence, Agent and original operation, with no active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures agent_delete_memory_receipt_rule(receipt, fence, slot, operation, allowed)))]
pub fn delete_memory_receipt(
    receipt: DeleteMemoryReceipt<'_>,
    fence: u64,
    slot: &str,
    operation: &str,
) -> bool {
    receipt.authority_fence == fence
        && receipt.slot == slot
        && receipt.operation == operation
        && receipt.active_turn.is_none()
}

// Rule — Delete appends one log entry and refuses sequence overflow before checking the proposed records.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures agent_delete_memory_sequence_rule(last, next)))]
pub fn delete_memory_sequence(last: u64) -> Option<u64> {
    last.checked_add(1)
}

// Rule — Require exact equality of all proposed publication records, then validate the projected conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires equal.requires((observed, expected)), valid.requires((expected,)),
        agent_delete_one_projection_answer(observed, expected, equal, valid),
    ensures agent_delete_memory_projection_rule(observed, expected, equal, valid, matches),
))]
pub fn delete_memory_projection<'a, T, E, V>(
    observed: &'a T,
    expected: &'a T,
    equal: E,
    valid: V,
) -> bool
where
    E: Fn(&'a T, &'a T) -> bool,
    V: Fn(&'a T) -> bool,
{
    equal(observed, expected) && valid(expected)
}

// Rule — Record a terminal Delete witness only for the transition from Deleting to Deleted.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures agent_delete_memory_witness_rule(current, next, record)))]
pub fn delete_memory_witness(current: AgentStatus, next: AgentStatus) -> bool {
    matches!(
        (current, next),
        (AgentStatus::Deleting, AgentStatus::Deleted)
    )
}

/// Lineage values compared for the witness under the same store lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteWitnessParents<'a> {
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// The Agent before its save and the terminal Agent to publish.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteWitnessAgent<'a> {
    pub status: AgentStatus,
    pub revision: u64,
    pub worktree: &'a str,
    pub parents: DeleteWitnessParents<'a>,
    pub lease: Option<&'a ActiveOpLease>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteWitnessLog<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub appended_at: &'a str,
    pub deleted: bool,
}

/// The existing witness guard observes the Agent, appended log, and removed Worktree in order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteWitnessCheck<'a> {
    Agent {
        previous: DeleteWitnessAgent<'a>,
        terminal: DeleteWitnessAgent<'a>,
        claim: &'a ActiveOpLease,
        terminal_fence: u64,
    },
    Log {
        observed: Option<DeleteWitnessLog<'a>>,
        agent: &'a str,
        sequence: u64,
        deleted_at: Option<&'a str>,
    },
    Worktree {
        status: WorktreeStatus,
        agent: Option<&'a str>,
        expected_agent: &'a str,
        parents: DeleteWitnessParents<'a>,
        expected_parents: DeleteWitnessParents<'a>,
    },
}

// Rule — Record a witness only for the exact executing Delete and its next terminal Agent, Deleted log, and linked removed Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures agent_delete_memory_witness_evidence_rule(observed, exact)))]
pub fn delete_memory_witness_evidence(observed: DeleteWitnessCheck<'_>) -> bool {
    match observed {
        DeleteWitnessCheck::Agent {
            previous,
            terminal,
            claim,
            terminal_fence,
        } => {
            let held = claim.observe();
            matches!(previous.status, AgentStatus::Deleting)
                && matches!(previous.lease, Some(previous) if same_lease(previous, claim))
                && previous.revision.checked_add(1) == Some(terminal.revision)
                && previous.worktree == terminal.worktree
                && previous.parents.workspace == terminal.parents.workspace
                && previous.parents.sandbox == terminal.parents.sandbox
                && previous.parents.owner == terminal.parents.owner
                && matches!(held.kind, MajorOpKind::DeleteAgent)
                && matches!(held.phase, OpExecPhase::Executing)
                && held.fence > 0
                && !held.id.is_empty()
                && held.fence == terminal_fence
                && matches!(terminal.status, AgentStatus::Deleted)
                && terminal.lease.is_none()
        }
        DeleteWitnessCheck::Log {
            observed,
            agent,
            sequence,
            deleted_at,
        } => {
            matches!(observed, Some(log)
                if log.agent == agent && log.sequence == sequence && log.deleted
                    && matches!(deleted_at, Some(at) if at == log.appended_at))
        }
        DeleteWitnessCheck::Worktree {
            status,
            agent,
            expected_agent,
            parents,
            expected_parents,
        } => {
            matches!(status, WorktreeStatus::Removed)
                && matches!(agent, Some(agent) if agent == expected_agent)
                && parents.workspace == expected_parents.workspace
                && parents.sandbox == expected_parents.sandbox
                && parents.owner == expected_parents.owner
        }
    }
}
