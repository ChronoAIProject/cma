//! Anchor of the private message checkpoint to its conversation, turn and log position.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("message_checkpoint_spec.rs");

/// Where an Agent stands in its native conversation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConversationPosition<'a> {
    pub conversation_id: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    pub active_turn: Option<u64>,
    pub last_sequence: u64,
}

/// Where a checkpoint was taken, and what it holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckpointAnchor<'a> {
    pub conversation_id: &'a str,
    pub runtime_generation: u64,
    pub active_turn: Option<u64>,
    pub after_sequence: u64,
    /// The checkpoint holds no message text.
    pub empty: bool,
    pub text_published: bool,
}

// Rule — Two positions share a conversation only when both name the same one, or neither names any.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_conversation_rule(left, right, same)))]
pub fn same_conversation(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

// Rule — Two optional numbers are the same only when both are absent or both are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_number_rule(left, right, same)))]
pub fn same_number(left: Option<u64>, right: Option<u64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

// Rule — A checkpoint matches an Agent in the same conversation, generation and turn. The log position is compared separately.
#[cfg_attr(verus_keep_ghost, verus_spec(within => ensures checkpoint_in_turn_rule(anchor, agent, within)))]
pub fn checkpoint_in_turn(anchor: CheckpointAnchor<'_>, agent: ConversationPosition<'_>) -> bool {
    same_conversation(agent.conversation_id, Some(anchor.conversation_id))
        && same_number(agent.runtime_generation, Some(anchor.runtime_generation))
        && same_number(agent.active_turn, anchor.active_turn)
}

// Rule — A checkpoint is current when it matches the Agent's turn and its last log position.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures checkpoint_current_rule(anchor, agent, current)))]
pub fn checkpoint_current(anchor: CheckpointAnchor<'_>, agent: ConversationPosition<'_>) -> bool {
    checkpoint_in_turn(anchor, agent) && anchor.after_sequence == agent.last_sequence
}

// Rule — Move only a held message to a later log position, and never into another conversation, generation or turn.
#[cfg_attr(verus_keep_ghost, verus_spec(moves => ensures checkpoint_reanchors_rule(anchor, agent, moves)))]
pub fn checkpoint_reanchors(anchor: CheckpointAnchor<'_>, agent: ConversationPosition<'_>) -> bool {
    !anchor.empty
        && anchor.after_sequence < agent.last_sequence
        && checkpoint_in_turn(anchor, agent)
}

/// How a held message is recovered for the Agent's present position.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointRecovery {
    Restore,
    /// Restore only after this many later rows prove that nothing else happened.
    CheckRows(u16),
    StartEmpty,
    Stale,
}

// Rule — Restore a current checkpoint. A message held in the same turn needs its later rows checked, at most one page of them. Everything else starts empty.
#[cfg_attr(verus_keep_ghost, verus_spec(recovery => ensures checkpoint_recovery_rule(anchor, agent, page, recovery)))]
pub fn checkpoint_recovery(
    anchor: CheckpointAnchor<'_>,
    agent: ConversationPosition<'_>,
    page: u16,
) -> CheckpointRecovery {
    if checkpoint_current(anchor, agent) {
        return CheckpointRecovery::Restore;
    }
    if anchor.empty || !checkpoint_in_turn(anchor, agent) {
        return CheckpointRecovery::StartEmpty;
    }
    if agent.last_sequence < anchor.after_sequence
        || agent.last_sequence - anchor.after_sequence > page as u64
    {
        return CheckpointRecovery::Stale;
    }
    CheckpointRecovery::CheckRows((agent.last_sequence - anchor.after_sequence) as u16)
}

// Rule — A later row keeps the message only when it is the Agent's next row and records a connection publication.
#[cfg_attr(verus_keep_ghost, verus_spec(keeps => ensures reconnection_row_rule(after_sequence, offset, same_agent, sequence, publishes_connection, keeps)))]
pub fn reconnection_row(
    after_sequence: u64,
    offset: usize,
    same_agent: bool,
    sequence: u64,
    publishes_connection: bool,
) -> bool {
    same_agent
        && publishes_connection
        && sequence > after_sequence
        && sequence - after_sequence - 1 == offset as u64
}

/// How a checkpoint follows an Agent update that it did not write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointAdvance {
    Keep,
    /// Move to the updated log position and turn.
    Follow,
    /// Keep the published text for the new generation and drop its output source.
    Reconnect {
        runtime_generation: u64,
        after_sequence: u64,
    },
    /// Drop the message of the finished turn.
    DropMessage {
        keep_output: bool,
    },
}

// Rule — Carry a checkpoint only within its own conversation: into the generation it already belongs to, across a reconnect of the same turn with published text, or into the first turn after an idle one. Any other change drops the message, and an unrelated checkpoint stays.
#[cfg_attr(verus_keep_ghost, verus_spec(advance => ensures checkpoint_advance_rule(anchor, current, next, advance)))]
pub fn checkpoint_advance(
    anchor: CheckpointAnchor<'_>,
    current: ConversationPosition<'_>,
    next: ConversationPosition<'_>,
) -> CheckpointAdvance {
    let conversation = same_conversation(current.conversation_id, next.conversation_id);
    let generation = same_number(current.runtime_generation, next.runtime_generation);
    let turn = same_number(current.active_turn, next.active_turn);
    if conversation && generation && turn {
        return if checkpoint_current(anchor, current) {
            CheckpointAdvance::Follow
        } else {
            CheckpointAdvance::Keep
        };
    }
    let own_conversation = same_conversation(current.conversation_id, Some(anchor.conversation_id));
    if conversation && !generation && turn && own_conversation {
        let replacement = same_number(next.runtime_generation, Some(anchor.runtime_generation));
        if replacement
            && current.active_turn.is_none()
            && anchor.active_turn.is_none()
            && anchor.empty
        {
            return CheckpointAdvance::Follow;
        }
        let held = checkpoint_in_turn(anchor, current)
            && current.active_turn.is_some()
            && anchor.text_published;
        if let (true, Some(renewed)) = (held, next.runtime_generation) {
            if renewed > 0 {
                let advances = anchor.after_sequence == current.last_sequence
                    && next.last_sequence >= anchor.after_sequence;
                return CheckpointAdvance::Reconnect {
                    runtime_generation: renewed,
                    after_sequence: if advances {
                        next.last_sequence
                    } else {
                        anchor.after_sequence
                    },
                };
            }
        }
    }
    if conversation && generation && current.active_turn.is_none() {
        if let Some(started) = next.active_turn {
            if started > 0
                && anchor.empty
                && next.last_sequence >= anchor.after_sequence
                && checkpoint_current(anchor, current)
            {
                return CheckpointAdvance::Follow;
            }
        }
    }
    CheckpointAdvance::DropMessage {
        keep_output: conversation && generation,
    }
}

/// The stored fields of a checkpoint that its format limits.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckpointShape {
    pub version: u32,
    pub update_id_valid: bool,
    pub fingerprint_valid: bool,
    pub conversation_id_bytes: usize,
    pub runtime_generation: u64,
    pub active_turn: Option<u64>,
    pub message_bytes: usize,
    pub text_published: bool,
    pub message_id_bytes: Option<usize>,
    /// Working state of a running recorder that must never be stored.
    pub working_state: bool,
    pub appended_rows: usize,
}

// Rule — A stored checkpoint has version 1, valid identities within 4096 bytes, a message of at most the durable limit only inside a turn, no working state, and at most one batch of appended rows.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures checkpoint_shape_valid_rule(shape, most_message_bytes, most_rows, valid)))]
pub fn checkpoint_shape_valid(
    shape: CheckpointShape,
    most_message_bytes: usize,
    most_rows: usize,
) -> bool {
    let turn_valid = match shape.active_turn {
        Some(turn) => turn > 0,
        None => shape.message_bytes == 0,
    };
    let message_id_valid = match shape.message_id_bytes {
        Some(bytes) => bytes <= 4096,
        None => true,
    };
    shape.version == 1
        && shape.update_id_valid
        && shape.fingerprint_valid
        && shape.conversation_id_bytes > 0
        && shape.conversation_id_bytes <= 4096
        && shape.runtime_generation > 0
        && turn_valid
        && message_id_valid
        && shape.message_bytes <= most_message_bytes
        && !(shape.text_published && shape.message_bytes == 0)
        && !shape.working_state
        && shape.appended_rows <= most_rows
}

// Rule — The rows that the last update appended have consecutive sequences from 1 up to the checkpoint's log position.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures appended_row_valid_rule(previous, sequence, after_sequence, valid)))]
pub fn appended_row_valid(previous: Option<u64>, sequence: u64, after_sequence: u64) -> bool {
    let follows = match previous {
        Some(previous) => previous < sequence && sequence - previous == 1,
        None => true,
    };
    follows && sequence > 0 && sequence <= after_sequence
}
