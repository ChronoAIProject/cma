//! Admission and refusal order for certified final-answer evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("answer_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures answer_in_snapshot(sequence, through, accepted)))]
pub fn in_snapshot(sequence: u64, through: u64) -> bool {
    sequence > 0 && sequence <= through
}

/// Every author a retained message can record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MessageRole {
    Owner,
    Agent,
}

/// The retained message record as it was read, before any role is refused.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MessageEvidence {
    pub sequence: u64,
    pub turn: u64,
    pub role: MessageRole,
}

/// Only an Agent message at the requested position may name its earlier turn.
#[cfg_attr(verus_keep_ghost, verus_spec(turn => ensures answer_message_owner(requested, evidence, turn)))]
pub fn message_turn(requested: u64, evidence: Option<MessageEvidence>) -> Option<u64> {
    match evidence {
        Some(MessageEvidence {
            sequence,
            turn,
            role: MessageRole::Agent,
        }) if sequence == requested && turn < sequence => Some(turn),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AnswerPoints {
    Corrupt,
    NotFound,
    Read([u64; 2]),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures answer_points_rule(
    requested, turn, last_answer, end, result,
)))]
pub fn answer_points(
    requested: u64,
    turn: u64,
    last_answer: Option<u64>,
    end: Option<u64>,
) -> AnswerPoints {
    if last_answer != Some(requested) {
        return AnswerPoints::NotFound;
    }
    match end {
        Some(end) => AnswerPoints::Read([turn, end]),
        None => AnswerPoints::Corrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures answer_terminal_rule(
    turn, completed_at, observed, accepted,
)))]
pub fn terminal_matches(
    turn: u64,
    completed_at: Option<&str>,
    observed: Option<(u64, &str)>,
) -> bool {
    match (completed_at, observed) {
        (Some(at), Some((sequence, time))) => turn == sequence && at == time,
        _ => false,
    }
}

/// Test the original message after applying the standard Unicode trim.
#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures answer_text_rule(trimmed, present)))]
pub fn has_answer_text(trimmed: &[u8]) -> bool {
    !trimmed.is_empty()
}
