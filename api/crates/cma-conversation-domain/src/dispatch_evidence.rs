//! Whether a fenced command still belongs to the running turn of its Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("dispatch_evidence_spec.rs");

/// The numbers under which a command was fenced for dispatch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DispatchMark {
    pub operation: u64,
    pub turn: u64,
    pub generation: u64,
}

/// What the ledger holds about a steering command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SteeringRecord {
    /// The command steers this Agent for the same owner, under its own claim.
    pub own_command: bool,
    pub response: bool,
    pub operation: u64,
    pub turn: u64,
    pub target: Option<u64>,
    /// The command was fenced at the time of the message.
    pub same_time: bool,
    /// The command was admitted before the Agent existed.
    pub older_than_agent: bool,
}

/// Whether an Agent can still open the conversation that it holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningStage {
    Starting,
    Ended,
    Other,
}

// Rule — A dispatch belongs to the active turn in the runtime generation that it was fenced for.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures dispatch_turn_rule(expected, active, generation, same_conversation, current),
))]
pub fn dispatch_turn_is_current(
    expected: DispatchMark,
    active: Option<u64>,
    generation: Option<u64>,
    same_conversation: bool,
) -> bool {
    same_conversation && active == Some(expected.turn) && generation == Some(expected.generation)
}

// Rule — The current operation is the fenced one, with the same turn and generation, and is still only fenced.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    ensures fenced_operation_rule(expected, operation, fenced, held),
))]
pub fn holds_fenced_operation(
    expected: DispatchMark,
    operation: Option<DispatchMark>,
    fenced: bool,
) -> bool {
    match operation {
        Some(held) => {
            fenced
                && held.operation == expected.operation
                && held.turn == expected.turn
                && held.generation == expected.generation
        }
        None => false,
    }
}

// Rule — Input reaches a live Agent that nobody asked to stop, under an active parent without a checkpoint in progress.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    ensures dispatch_open_rule(live, stopping, parent_active, capturing, open),
))]
pub fn dispatch_is_open(live: bool, stopping: bool, parent_active: bool, capturing: bool) -> bool {
    live && !stopping && parent_active && !capturing
}

// Rule — The first message of a Trigger stays bound to the fence and to the turn of its dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    ensures first_dispatch_rule(expected, first, held),
))]
pub fn holds_first_dispatch(expected: DispatchMark, first: Option<(u64, Option<u64>)>) -> bool {
    match first {
        Some((fence, Some(turn))) => fence == expected.operation && turn == expected.turn,
        _ => false,
    }
}

// Rule — A steering message names its command only when the ledger fenced that command for the same row, for an earlier turn, and without a response.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures steering_binding_rule(record, operation, valid),
))]
pub fn valid_steering_binding(record: SteeringRecord, operation: u64) -> bool {
    record.own_command
        && !record.response
        && record.operation == operation
        && record.turn < operation
        && record.target == Some(record.turn)
        && record.same_time
        && !record.older_than_agent
}

// Rule — An interrupting message takes the place directly after its interrupt. Without a next place there is no answer.
#[cfg_attr(verus_keep_ghost, verus_spec(follows =>
    ensures message_order_rule(control, message, follows),
))]
pub fn message_follows_control(control: u64, message: u64) -> Option<bool> {
    let next = control.checked_add(1)?;
    Some(message == next)
}

// Rule — An interrupting message has a response, waits for the turn that its interrupt targets, and shares the request of the interrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures interrupting_message_rule(interrupts, response, same_request, after, target, valid),
))]
pub fn valid_interrupting_message(
    interrupts: bool,
    response: bool,
    same_request: bool,
    after: Option<u64>,
    target: u64,
) -> bool {
    interrupts && response && same_request && after == Some(target)
}

// Rule — An Agent holds an unpublished conversation only in its first generation, before it was ready or had a turn or an operation, and under no other lease than its start.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    ensures unpublished_open_rule(generation, was_ready, busy, stage, other_lease, open),
))]
pub fn may_hold_unpublished_open(
    generation: Option<u64>,
    was_ready: bool,
    busy: bool,
    stage: OpeningStage,
    other_lease: bool,
) -> bool {
    let permitted = match stage {
        OpeningStage::Starting => !other_lease,
        OpeningStage::Ended => true,
        OpeningStage::Other => false,
    };
    generation == Some(1) && !was_ready && !busy && permitted
}

// Rule — A deadline ends only an unfinished message of the same Agent and command, dispatched for exactly the turn that it bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(ends =>
    ensures expiring_command_rule(target, dispatch, same_command, message, finished, ends),
))]
pub fn deadline_ends_command(
    target: DispatchMark,
    dispatch: DispatchMark,
    same_command: bool,
    message: bool,
    finished: bool,
) -> bool {
    same_command
        && message
        && !finished
        && dispatch.turn == target.turn
        && dispatch.operation == target.operation
        && dispatch.generation == target.generation
}

// Rule — A held checkpoint does not come from a later generation, and its unfinished text belongs to the current turn.
#[cfg_attr(verus_keep_ghost, verus_spec(settles =>
    ensures expiring_checkpoint_rule(held, target, empty, current, settles),
))]
pub fn deadline_settles_checkpoint(held: u64, target: u64, empty: bool, current: bool) -> bool {
    held <= target && (empty || current)
}
