#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_fact_rules_spec.rs");

use cma_types::seconds_from_rfc3339;

use crate::retained_text::{valid_retained_model, valid_retained_native_id};

/// Original source positions selected for retained response evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ResponseFactPositions {
    pub turn: u64,
    pub through: u64,
    pub usage_turn: Option<u64>,
    pub usage: Option<u64>,
    pub approval: Option<u64>,
    pub prewrite: Option<u64>,
    pub terminal: Option<u64>,
    pub failed: bool,
}

// Rule — Response evidence belongs to the exact source interval, with adjacent prewrite failure evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures response_fact_positions_rule(evidence, valid),
))]
pub fn valid_response_fact_positions(evidence: ResponseFactPositions) -> bool {
    match (evidence.usage_turn, evidence.usage) {
        (None, None) => {}
        (Some(turn), Some(seq))
            if turn == evidence.turn && seq > evidence.turn && seq <= evidence.through => {}
        _ => return false,
    }
    if let Some(seq) = evidence.approval {
        if seq <= evidence.turn || seq > evidence.through {
            return false;
        }
        if let Some(terminal) = evidence.terminal {
            if seq >= terminal {
                return false;
            }
        }
    }
    if let Some(seq) = evidence.prewrite {
        // Preserve the original checked comparison, including overflow versus no terminal.
        return seq > evidence.turn && seq.checked_add(1) == evidence.terminal && evidence.failed;
    }
    true
}

/// Terminal distinctions used to certify the retained source interval.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TurnFactOutcome {
    Active,
    Completed,
    Failed,
    Interrupted,
}

/// Positions and terminal evidence borrowed from one retained turn record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnFactPositions {
    pub turn: u64,
    pub through: u64,
    pub generation: u64,
    pub usage_turn: Option<u64>,
    pub usage: Option<u64>,
    pub previous: Option<u64>,
    pub owner: Option<u64>,
    pub first_assistant: Option<u64>,
    /// Log position and whether the last message is from the Agent.
    pub last_message: Option<(u64, bool)>,
    pub metadata: Option<u64>,
    pub terminal: Option<u64>,
    pub first_gap: Option<u64>,
    pub lost_frames: u64,
    pub source_completed: bool,
    pub outcome: TurnFactOutcome,
}

// Rule — Certify turn positions against the source interval and bind terminal and gap evidence to the outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures turn_fact_positions_rule(facts, valid),
))]
pub fn valid_turn_fact_positions(facts: TurnFactPositions) -> bool {
    if facts.turn == 0 || facts.turn > facts.through || facts.generation == 0 {
        return false;
    }

    match (facts.usage_turn, facts.usage) {
        (None, None) => {}
        (Some(turn), Some(sequence))
            if turn == facts.turn && sequence > facts.turn && sequence <= facts.through => {}
        _ => return false,
    }
    if matches!(facts.previous, Some(sequence) if sequence == 0 || sequence >= facts.turn) {
        return false;
    }
    if !matches!(facts.owner, Some(sequence) if sequence > 0 && sequence <= facts.through && sequence != facts.turn)
    {
        return false;
    }
    if matches!(facts.first_assistant, Some(sequence) if sequence <= facts.turn || sequence > facts.through)
        || matches!(facts.metadata, Some(sequence) if sequence <= facts.turn || sequence > facts.through)
    {
        return false;
    }
    let Some((last, assistant)) = facts.last_message else {
        return false;
    };
    if last == 0 || last > facts.through || (assistant && last <= facts.turn) {
        return false;
    }
    if matches!(facts.terminal, Some(end) if end <= facts.turn || end > facts.through || end <= last)
    {
        return false;
    }
    match facts.first_gap {
        Some(gap) => {
            if facts.lost_frames == 0
                || gap <= facts.turn
                || gap > facts.through
                || matches!(facts.terminal, Some(end) if gap >= end)
            {
                return false;
            }
        }
        None if facts.lost_frames > 0 => return false,
        None => {}
    }
    match facts.outcome {
        TurnFactOutcome::Active => facts.terminal.is_none() && !facts.source_completed,
        TurnFactOutcome::Completed => {
            facts.terminal.is_some() && facts.source_completed && facts.lost_frames == 0
        }
        TurnFactOutcome::Failed | TurnFactOutcome::Interrupted => facts.terminal.is_some(),
    }
}

// Rule — Select the exact last message only for a completed, gap-free turn with nonempty Agent text.
#[cfg_attr(verus_keep_ghost, verus_spec(answer =>
    ensures final_turn_answer_rule(completed, lost_frames, last_message, answer),
))]
pub fn final_turn_answer(
    completed: bool,
    lost_frames: u64,
    last_message: Option<(u64, bool, bool)>,
) -> Option<u64> {
    if !completed || lost_frames != 0 {
        return None;
    }
    match last_message {
        Some((sequence, true, true)) => Some(sequence),
        _ => None,
    }
}

/// The response evidence and main interval are checked against one retained turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnFactEvidence<'a> {
    pub positions: TurnFactPositions,
    pub response_usage_turn: Option<u64>,
    pub response_usage_sequence: Option<u64>,
    pub approval_change_sequence: Option<u64>,
    pub prewrite_failure_sequence: Option<u64>,
    pub conversation_id: &'a str,
    pub model: Option<&'a str>,
    pub started_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnFactValidation {
    Valid,
    ResponseOutOfInterval,
    TurnOutOfInterval,
}

// Rule — Response evidence refuses first. Otherwise certify the original identifier, model,
// timestamp and turn positions against the same retained interval.
#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures turn_fact_validation_rule(evidence, decision)))]
pub fn validate_turn_fact_evidence(evidence: TurnFactEvidence<'_>) -> TurnFactValidation {
    let positions = evidence.positions;
    if !valid_response_fact_positions(ResponseFactPositions {
        turn: positions.turn,
        through: positions.through,
        usage_turn: evidence.response_usage_turn,
        usage: evidence.response_usage_sequence,
        approval: evidence.approval_change_sequence,
        prewrite: evidence.prewrite_failure_sequence,
        terminal: positions.terminal,
        failed: matches!(positions.outcome, TurnFactOutcome::Failed),
    }) {
        return TurnFactValidation::ResponseOutOfInterval;
    }
    if !valid_retained_native_id(evidence.conversation_id)
        || !valid_retained_model(evidence.model)
        || seconds_from_rfc3339(evidence.started_at).is_none()
        || !valid_turn_fact_positions(positions)
    {
        return TurnFactValidation::TurnOutOfInterval;
    }
    TurnFactValidation::Valid
}
