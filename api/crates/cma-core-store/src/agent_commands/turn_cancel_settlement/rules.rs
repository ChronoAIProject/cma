//! Which Agent, message and lease the interruption of one turn may settle.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The cutoff of a turn beside the Agent that ran it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnCutoff<'a> {
    pub agent: &'a str,
    pub turn: u64,
    pub sequence: u64,
}

// Rule — Only a pause ends the turn that its Agent was running, at a cutoff of this Agent and turn after the stored history.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures paused_turn_rule(pause, cutoff, agent, last_seq, active_turn, ends)))]
pub fn pause_ends_turn(
    pause: bool,
    cutoff: TurnCutoff<'_>,
    agent: &str,
    last_seq: u64,
    active_turn: Option<u64>,
) -> bool {
    pause
        && cutoff.agent == agent
        && cutoff.sequence > last_seq
        && match active_turn {
            Some(turn) => turn == cutoff.turn,
            None => false,
        }
}

/// The identity, conversation and runtime of one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnAgent<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub created_at: &'a str,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
}

// Rule — The Agent stored after an interruption must be the one that ran the turn, in the same conversation and runtime. No turn may run any more, and the cutoff must be part of its history.
#[cfg_attr(verus_keep_ghost, verus_spec(stopped => ensures stopped_agent_rule(stored, previous, in_turn, last_seq, cutoff, stopped)))]
pub fn agent_was_stopped(
    stored: TurnAgent<'_>,
    previous: TurnAgent<'_>,
    in_turn: bool,
    last_seq: u64,
    cutoff: u64,
) -> bool {
    stored.owner == previous.owner
        && stored.sandbox == previous.sandbox
        && stored.created_at == previous.created_at
        && match (stored.conversation, previous.conversation) {
            (Some(stored), Some(previous)) => stored == previous,
            (None, None) => true,
            _ => false,
        }
        && match (stored.generation, previous.generation) {
            (Some(stored), Some(previous)) => stored == previous,
            (None, None) => true,
            _ => false,
        }
        && !in_turn
        && last_seq >= cutoff
}

/// The message that started a turn, when that turn is paused.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PausedMessage {
    pub ended: bool,
    pub same_interruption: bool,
    pub dispatched_at: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PausedMessageStep {
    Without,
    Confirm,
    Interrupt,
    Conflict,
}

// Rule — At most one message may have started the paused turn. An ended message must hold this very interruption. A running one is interrupted when it was sent inside the history before the pause.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures paused_message_rule(several, message, last_seq, step)))]
pub fn paused_message_step(
    several: bool,
    message: Option<PausedMessage>,
    last_seq: u64,
) -> PausedMessageStep {
    if several {
        return PausedMessageStep::Conflict;
    }
    let Some(message) = message else {
        return PausedMessageStep::Without;
    };
    if message.ended {
        return if message.same_interruption {
            PausedMessageStep::Confirm
        } else {
            PausedMessageStep::Conflict
        };
    }
    match message.dispatched_at {
        Some(sequence) if sequence <= last_seq => PausedMessageStep::Interrupt,
        _ => PausedMessageStep::Conflict,
    }
}

/// One worker's claim on one command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimIdentity<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub holder: &'a str,
    pub fence: u64,
}

// Rule — A Stop that ends releases the lane only when the lane is still held under the claim that sent the Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures stop_lease_rule(held, sent_by, ends)))]
pub fn stop_lease_ends(held: Option<ClaimIdentity<'_>>, sent_by: ClaimIdentity<'_>) -> bool {
    match held {
        Some(held) => {
            held.agent == sent_by.agent
                && held.command == sent_by.command
                && held.holder == sent_by.holder
                && held.fence == sent_by.fence
        }
        None => false,
    }
}

// Rule — A completed Stop still needs the message that it interrupted, with the same outcome and the same runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures interrupted_message_rule(interrupted, same_outcome, sent_to, generation, holds)))]
pub fn interrupted_message_holds(
    interrupted: bool,
    same_outcome: bool,
    sent_to: Option<u64>,
    generation: Option<u64>,
) -> bool {
    interrupted
        && same_outcome
        && match (sent_to, generation) {
            (Some(sent_to), Some(generation)) => sent_to == generation,
            _ => false,
        }
}

// Rule — The cutoff of a completed Stop must lie inside the history of the Agent that the Stop was sent to.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures retained_cutoff_rule(created_at, stopped, last_seq, cutoff, retained)))]
pub fn cutoff_is_retained(created_at: &str, stopped: &str, last_seq: u64, cutoff: u64) -> bool {
    created_at == stopped && cutoff <= last_seq
}

// Rule — An interruption is settled only when the log holds exactly its entry at the cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures stored_interruption_rule(found, stored)))]
pub fn interruption_is_stored(found: Option<bool>) -> bool {
    match found {
        Some(same) => same,
        None => false,
    }
}
