//! Exact Agent write and receipt fields for the Delete terminal transaction.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("terminal_spec.rs");

/// Values written to the settled Agent, its Deleted log entry, and its receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DeleteTerminalFrame<'a, F> {
    pub status: AgentStatus,
    pub revision: u64,
    pub sequence: u64,
    pub settled_at: &'a str,
    pub agent_fence: u64,
    pub write_fence: u64,
    pub operation_id: &'a str,
    pub finality: F,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeleteTerminalWrite<'a, F> {
    RevisionExhausted,
    SequenceExhausted,
    Publish(DeleteTerminalFrame<'a, F>),
}

/// Rule — Publish one successor revision and one Deleted log entry with the
/// settlement time and original finality, checking revision before sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_terminal_frame_result(revision, sequence, settled_at, agent_fence, write_fence, operation_id, finality, result),
))]
pub fn delete_terminal_frame<'a, F>(
    revision: u64,
    sequence: u64,
    settled_at: &'a str,
    agent_fence: u64,
    write_fence: u64,
    operation_id: &'a str,
    finality: F,
) -> DeleteTerminalWrite<'a, F> {
    let Some(revision) = revision.checked_add(1) else {
        return DeleteTerminalWrite::RevisionExhausted;
    };
    let Some(sequence) = sequence.checked_add(1) else {
        return DeleteTerminalWrite::SequenceExhausted;
    };

    DeleteTerminalWrite::Publish(DeleteTerminalFrame {
        status: AgentStatus::Deleted,
        revision,
        sequence,
        settled_at,
        agent_fence: if agent_fence > write_fence {
            agent_fence
        } else {
            write_fence
        },
        write_fence,
        operation_id,
        finality,
    })
}

/// The three finality sources accepted by the Agent Delete transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteFinalitySource {
    Purged,
    Undispatched,
    Offline,
}

/// The predecessor's scope, revision and log tail used by the guarded write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeleteTerminalTarget<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub revision: u64,
    pub sequence: u64,
}

/// The selector to use for both the preflight read and the terminal write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeleteTerminalGuard<'a, L> {
    pub target: DeleteTerminalTarget<'a>,
    pub lease: &'a L,
    pub write_fence: u64,
    pub status: AgentStatus,
    pub require_live_custody: bool,
}

/// Rule — Bind the exact Deleting row and lease. Receiver and undispatched
/// finality require expiry strictly after the store clock, while an offline
/// cascade uses its already-held parent authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    delete_terminal_guard_result(source, target, lease, write_fence, result),
))]
pub fn delete_terminal_guard<'a, L>(
    source: DeleteFinalitySource,
    target: DeleteTerminalTarget<'a>,
    lease: &'a L,
    write_fence: u64,
) -> DeleteTerminalGuard<'a, L> {
    DeleteTerminalGuard {
        target,
        lease,
        write_fence,
        status: AgentStatus::Deleting,
        require_live_custody: matches!(
            source,
            DeleteFinalitySource::Purged | DeleteFinalitySource::Undispatched
        ),
    }
}
