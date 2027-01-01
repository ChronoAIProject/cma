//! Queue custody, FIFO selection and recovery of an abandoned dispatch.

use crate::operation_commit::rules::operation_last_sequence;
use crate::operation_outcome::rules::WriteReply;

pub use cma_sandbox_domain::{
    agent_operation_delivery::AgentOperationDelivery,
    queued_message::QueuedMessageState,
    status::{AgentStatus, SandboxStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Parent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub status: SandboxStatus,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentBinding<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentGate {
    Missing,
    Inactive,
    Current,
}

// Rule — A mismatched owner or sandbox is absent even when the supplied parent is inactive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_parent_rule(agent, parent, result)))]
pub fn queue_parent(agent: AgentBinding<'_>, parent: Parent<'_>) -> ParentGate {
    if agent.sandbox != parent.sandbox || agent.owner != parent.owner {
        ParentGate::Missing
    } else if matches!(parent.status, SandboxStatus::Active) {
        ParentGate::Current
    } else {
        ParentGate::Inactive
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Item<'a> {
    pub sequence: u64,
    pub state: QueuedMessageState,
    pub payload: &'a str,
    pub fenced_at: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Positions {
    pub first: Option<usize>,
    pub requested: Option<usize>,
}

// Rule — Delivered rows can be passed over. A recovery or dispatch fence still owns the head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_positions_rule(items, sequence, result)))]
pub fn queue_positions(items: &[Item<'_>], sequence: u64) -> Positions {
    let mut first = None;
    let mut requested = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= items.len(),
            first is Some ==> first->Some_0 < index && !(items@[first->Some_0 as int].state is Delivered),
            forall|i: int| 0 <= i < index && (first is None || i < first->Some_0) ==>
                (#[trigger] items@[i]).state is Delivered,
            requested is Some ==> requested->Some_0 < index && items@[requested->Some_0 as int].sequence == sequence,
            forall|i: int| 0 <= i < index && (requested is None || i < requested->Some_0) ==>
                (#[trigger] items@[i]).sequence != sequence,
        decreases items.len() - index
    ))]
    while index < items.len() {
        if first.is_none() && !matches!(items[index].state, QueuedMessageState::Delivered) {
            first = Some(index);
        }
        if requested.is_none() && items[index].sequence == sequence {
            requested = Some(index);
        }
        index += 1;
    }
    Positions { first, requested }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Dispatch {
    pub status: AgentStatus,
    pub active_turn: Option<u64>,
    pub settled: bool,
    pub stop_requested: bool,
    pub delivery: Option<AgentOperationDelivery>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchPlan {
    Status,
    Conflict,
    Absent,
    Fence(usize),
}

// Rule — Only an idle Ready Agent can take the exact first queued message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_dispatch_rule(agent, items, sequence, result)))]
pub fn queue_dispatch(agent: Dispatch, items: &[Item<'_>], sequence: u64) -> DispatchPlan {
    if !matches!(agent.status, AgentStatus::Ready) {
        return DispatchPlan::Status;
    }
    if agent.active_turn.is_some()
        || !agent.settled
        || agent.stop_requested
        || matches!(
            agent.delivery,
            Some(AgentOperationDelivery::DispatchFenced | AgentOperationDelivery::RecoveryRequired)
        )
    {
        return DispatchPlan::Conflict;
    }
    let positions = queue_positions(items, sequence);
    let Some(index) = positions.first else {
        return DispatchPlan::Absent;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(head_at(items, index as int)); }
    let item = items[index];
    if item.sequence == sequence && matches!(item.state, QueuedMessageState::Queued) {
        // Admission checks the unsettled head. The existing write selects the first row with this sequence.
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(positions.requested is Some);
        }
        DispatchPlan::Fence(positions.requested.unwrap())
    } else {
        DispatchPlan::Conflict
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueSettlement {
    Skip,
    Missing,
    Replaced,
    Deliver(usize),
    Retry(usize),
    Recover(usize),
}

// Rule — Settle the first row associated with the write. Only confirmation can promote a recovery fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_settlement_rule(items, sequence, send, result)))]
pub fn queue_settlement(items: &[Item<'_>], sequence: Option<u64>, send: WriteReply) -> QueueSettlement {
    let Some(sequence) = sequence else {
        return QueueSettlement::Skip;
    };
    let Some(index) = queue_positions(items, sequence).requested else {
        return QueueSettlement::Missing;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(requested_at(items, sequence, index as int)); }
    if !matches!(items[index].state, QueuedMessageState::DispatchFenced)
        && !(matches!(send, WriteReply::Confirmed)
            && matches!(items[index].state, QueuedMessageState::RecoveryRequired))
    {
        return QueueSettlement::Replaced;
    }
    match send {
        WriteReply::Confirmed => QueueSettlement::Deliver(index),
        WriteReply::Unwritten => QueueSettlement::Retry(index),
        WriteReply::Ambiguous => QueueSettlement::Recover(index),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueSequenceError {
    OperationOverflow,
    TurnOverflow,
}

// Rule — A queued dispatch records its operation first and its turn next.
// Preserve the first of the two sequence allocations that would overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_sequences_rule(previous, result)))]
pub fn queue_sequences(previous: u64) -> Result<(u64, u64), QueueSequenceError> {
    let operation = operation_last_sequence(previous, 1).ok_or(QueueSequenceError::OperationOverflow)?;
    let turn = operation_last_sequence(operation, 1).ok_or(QueueSequenceError::TurnOverflow)?;
    Ok((operation, turn))
}
