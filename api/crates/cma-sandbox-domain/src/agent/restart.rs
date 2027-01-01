//! Decide when the owner of a stopped Agent may restart it.

use crate::agent_operation_delivery::{
    permits_operation_delivery, AgentOperationDelivery, OperationDeliveryAction,
};
use crate::first_message::delivery::delivery_ended;
use crate::first_message_shape::FirstMessageDelivery;
use crate::status::AgentStatus;
use crate::store::AgentStopReason;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_spec.rs");

/// What the record of a stopped Agent holds when its owner asks for a restart. The times are in seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StoppedAgent<'a> {
    pub status: AgentStatus,
    pub stop: Option<&'a AgentStopReason>,
    pub requested_stop: Option<&'a AgentStopReason>,
    pub stopped_at: Option<u64>,
    pub updated_at: Option<u64>,
    pub was_ready: bool,
    pub deleted: bool,
    pub failed: bool,
    pub queued: usize,
    pub first_message: Option<FirstMessageDelivery>,
    pub operation: Option<AgentOperationDelivery>,
    pub settled: bool,
    pub active_turn: Option<u64>,
    pub revision: u64,
    pub last_sequence: u64,
}

/// What an admitted restart changes in the counters, and whether it ends a turn that the stop left open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartPlan {
    pub revision: u64,
    pub last_sequence: u64,
    pub interrupted: bool,
}

// Rule — A restart needs a settled owner stop with nothing open, in the order stop, last change, request. It counts one revision, and one log row for a turn that the stop left open.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures owner_restart_rule(agent, requested_at, plan)))]
pub fn owner_restart(agent: StoppedAgent<'_>, requested_at: Option<u64>) -> Option<RestartPlan> {
    let (Some(stopped_at), Some(updated_at), Some(requested_at)) =
        (agent.stopped_at, agent.updated_at, requested_at)
    else {
        return None;
    };
    let message_open = match agent.first_message {
        Some(state) => !delivery_ended(state),
        None => false,
    };
    let dispatch_held = match agent.operation {
        Some(state) => permits_operation_delivery(state, OperationDeliveryAction::HoldDispatch),
        None => false,
    };
    if !matches!(agent.status, AgentStatus::Stopped)
        || !matches!(agent.stop, Some(AgentStopReason::Owner))
        || agent.requested_stop.is_some()
        || stopped_at > updated_at
        || updated_at > requested_at
        || !agent.was_ready
        || agent.deleted
        || agent.failed
        || agent.queued > 0
        || message_open
        || dispatch_held
        || !agent.settled
        || agent.revision == u64::MAX
    {
        return None;
    }
    let last_sequence = match agent.active_turn {
        Some(_) => next_sequence(agent.last_sequence)?,
        None => agent.last_sequence,
    };
    Some(RestartPlan {
        revision: agent.revision + 1,
        last_sequence,
        interrupted: agent.active_turn.is_some(),
    })
}

// Rule — A log row gets the next number while there is one.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_sequence_rule(last, next)))]
pub fn next_sequence(last: u64) -> Option<u64> {
    if last < u64::MAX {
        Some(last + 1)
    } else {
        None
    }
}

// Rule — An owner stop leaves the turn of its open first message to settle, when the log holds that turn and no other turn is active.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures open_message_turn_rule(status, stop, first_message, turn, last_sequence, active_turn, open)))]
pub fn open_message_turn(
    status: AgentStatus,
    stop: Option<&AgentStopReason>,
    first_message: Option<FirstMessageDelivery>,
    turn: Option<u64>,
    last_sequence: u64,
    active_turn: Option<u64>,
) -> Option<u64> {
    let (Some(state), Some(turn)) = (first_message, turn) else {
        return None;
    };
    let own_turn = match active_turn {
        Some(active) => active == turn,
        None => true,
    };
    if !delivery_ended(state)
        && matches!(status, AgentStatus::Stopped)
        && matches!(stop, Some(AgentStopReason::Owner))
        && turn > 0
        && turn <= last_sequence
        && own_turn
    {
        Some(turn)
    } else {
        None
    }
}

// Rule — A direct restart is refused while a turn is still open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closed_turn_rule(active_turn, result)))]
pub fn require_closed_turn(active_turn: Option<u64>) -> Result<(), SandboxModelError> {
    match active_turn {
        None => Ok(()),
        Some(_) => Err(SandboxModelError::InvalidValue {
            field: "agent.restart",
        }),
    }
}

// Rule — A restart after an interruption settles only the open first message of exactly that turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures named_turn_rule(open, turn, result)))]
pub fn require_open_turn(open: Option<u64>, turn: u64) -> Result<(), SandboxModelError> {
    let named = match open {
        Some(open) => open == turn,
        None => false,
    };
    if named {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue {
            field: "agent.restart.first_message",
        })
    }
}
