//! Qualification of the stored Agent Delete receipt after an ambiguous commit.

use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("terminal_receipt_spec.rs");

/// The three parent IDs and the Agent and owner that bind a Delete receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteReceiptIdentity<T> {
    pub agent: T,
    pub owner: T,
    pub sandbox: T,
    pub workspace: T,
    pub worktree: T,
}

/// Rule — The receipt belongs to the Deleted Agent with a valid timestamp and
/// the exact Agent, owner, Sandbox, Workspace and Worktree in the row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_receipt_subject_result(status, deleted_at, expected, row, result),
))]
pub fn delete_receipt_subject(
    status: AgentStatus,
    deleted_at: Option<u64>,
    expected: DeleteReceiptIdentity<&str>,
    row: DeleteReceiptIdentity<Option<&str>>,
) -> bool {
    matches!(status, AgentStatus::Deleted)
        && deleted_at.is_some()
        && matches!(row.agent, Some(agent) if agent == expected.agent)
        && matches!(row.owner, Some(owner) if owner == expected.owner)
        && matches!(row.sandbox, Some(sandbox) if sandbox == expected.sandbox)
        && matches!(row.workspace, Some(workspace) if workspace == expected.workspace)
        && matches!(row.worktree, Some(worktree) if worktree == expected.worktree)
}

/// BSON integer and text fields read from the Agent and settlement marker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeleteReceiptMarker<'a> {
    pub row_revision: Option<i64>,
    pub operation: Option<&'a str>,
    pub write_fence: Option<i64>,
    pub settled_revision: Option<i64>,
}

/// Rule — The receipt records the same executing Delete, writer fence, and
/// Agent revision as the stored lease and row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_receipt_marker_result(lease, revision, marker, result),
))]
pub fn delete_receipt_marker(
    lease: &LeaseObservation<'_>,
    revision: u64,
    marker: DeleteReceiptMarker<'_>,
) -> bool {
    if lease.fence > i64::MAX as u64 || revision > i64::MAX as u64 {
        return false;
    }
    matches!(lease.kind, MajorOpKind::DeleteAgent)
        && matches!(lease.phase, OpExecPhase::Executing)
        && !lease.id.is_empty()
        && lease.origin > 0
        && lease.origin <= lease.fence
        && marker.row_revision == Some(revision as i64)
        && matches!(marker.operation, Some(id) if id == lease.id)
        && marker.write_fence == Some(lease.fence as i64)
        && marker.settled_revision == Some(revision as i64)
}

/// Decoded typed evidence in the finality column.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DeleteReceiptEvidence<'a> {
    Undispatched {
        fields: usize,
    },
    Offline {
        fields: usize,
        sandbox_fence: Option<i64>,
    },
    Purged {
        fence: u64,
        slot: &'a str,
        operation: &'a str,
    },
}

/// Remaining checks after reading terminal finality.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeleteReceiptNext<'a> {
    Refuse,
    VerifyEmptyJournal,
    VerifyPurgeKey(&'a str),
    Accept,
}

/// Rule — Accept only exact local finality, or request the remaining journal
/// or effect-key check for the matching Delete receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_receipt_next_result(evidence, agent, writer_fence, result),
))]
pub fn delete_receipt_next<'a>(
    evidence: DeleteReceiptEvidence<'a>,
    agent: &str,
    writer_fence: u64,
) -> DeleteReceiptNext<'a> {
    match evidence {
        DeleteReceiptEvidence::Undispatched { fields: 1 } => DeleteReceiptNext::VerifyEmptyJournal,
        DeleteReceiptEvidence::Offline {
            fields: 2,
            sandbox_fence: Some(fence),
        } if fence > 0 => DeleteReceiptNext::Accept,
        DeleteReceiptEvidence::Purged {
            fence,
            slot,
            operation,
        } if fence == writer_fence && slot == agent => DeleteReceiptNext::VerifyPurgeKey(operation),
        _ => DeleteReceiptNext::Refuse,
    }
}

/// Exact selector operands for reading back an ambiguous terminal commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeleteReadbackFrame<'a, L, F> {
    pub subject: DeleteReceiptIdentity<&'a str>,
    pub status: AgentStatus,
    pub revision: i64,
    pub lease: &'a L,
    pub finality: F,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeleteReadback<'a, L, F> {
    RevisionExhausted,
    RevisionOutsideBson,
    Read(DeleteReadbackFrame<'a, L, F>),
}

/// Rule — Read the exact Deleted successor and the original lease and finality
/// in the transaction's snapshot, after checking overflow before BSON range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_readback_frame_result(previous_revision, subject, lease, finality, result),
))]
pub fn delete_readback_frame<'a, L, F>(
    previous_revision: u64,
    subject: DeleteReceiptIdentity<&'a str>,
    lease: &'a L,
    finality: F,
) -> DeleteReadback<'a, L, F> {
    let Some(revision) = previous_revision.checked_add(1) else {
        return DeleteReadback::RevisionExhausted;
    };
    let Some(revision) = cma_kit_mongo::integer::signed_value(revision) else {
        return DeleteReadback::RevisionOutsideBson;
    };
    DeleteReadback::Read(DeleteReadbackFrame {
        subject,
        status: AgentStatus::Deleted,
        revision,
        lease,
        finality,
    })
}
