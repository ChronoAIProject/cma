//! Whether a retained operation still belongs to the turn that a recovery wants to settle.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_custody_spec.rs");

/// The position of one operation in its turn and runtime generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnOperation {
    pub sequence: u64,
    pub turn: u64,
    pub generation: u64,
}

// Rule — An operation blocks the settlement of a stale turn unless it is the dispatched message itself or a later settled control of the same turn and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(blocks =>
    ensures stale_operation_rule(operation, dispatch, sends_message, settled_control, blocks),
))]
pub fn blocks_stale_turn(
    operation: TurnOperation,
    dispatch: TurnOperation,
    sends_message: bool,
    settled_control: bool,
) -> bool {
    if operation.turn != dispatch.turn || operation.generation != dispatch.generation {
        return true;
    }
    if operation.sequence == dispatch.sequence {
        return !sends_message;
    }
    operation.sequence < dispatch.sequence || !settled_control
}

// Rule — A dispatched message is still unconfirmed only while the retained operation is that exact unconfirmed message.
#[cfg_attr(verus_keep_ghost, verus_spec(awaiting =>
    ensures unconfirmed_message_rule(operation, dispatch, unconfirmed, awaiting),
))]
pub fn is_unconfirmed_message(
    operation: TurnOperation,
    dispatch: TurnOperation,
    unconfirmed: bool,
) -> bool {
    unconfirmed
        && operation.sequence == dispatch.sequence
        && operation.turn == dispatch.turn
        && operation.generation == dispatch.generation
}

// Rule — A confirmed interrupt stops a turn only when it came after the message of that same turn and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(stops =>
    ensures confirmed_stop_rule(operation, message, confirmed_interrupt, stops),
))]
pub fn stops_turn(
    operation: TurnOperation,
    message: TurnOperation,
    confirmed_interrupt: bool,
) -> bool {
    confirmed_interrupt
        && operation.sequence > message.sequence
        && operation.turn == message.turn
        && operation.generation == message.generation
}
