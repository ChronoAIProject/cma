#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Indexed turn lookup needs a positive turn within the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == indexed_turn_admission_rule(turn, through)))]
pub fn turn_in_snapshot(turn: u64, through: u64) -> bool {
    turn != 0 && turn <= through
}

// Rule — Both retained records must identify the requested turn and respect its certified source extent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == indexed_turn_lineage_rule(agent, retained_agent, turn, indexed_turn, facts_turn, indexed_through, snapshot_through, terminal)))]
pub fn turn_index_matches(
    agent: &str,
    retained_agent: &str,
    turn: u64,
    indexed_turn: u64,
    facts_turn: u64,
    indexed_through: u64,
    snapshot_through: u64,
    terminal: Option<u64>,
) -> bool {
    agent == retained_agent
        && turn == indexed_turn
        && turn == facts_turn
        && indexed_through <= snapshot_through
        && !matches!(terminal, Some(sequence) if sequence > indexed_through)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SourcePoints {
    pub start: u64,
    pub successor: Option<u64>,
}

// Rule — Check the original start and, when covered, the immediate row after the index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_turn_points_rule(turn, indexed_through, snapshot_through, result)))]
pub fn point_request(turn: u64, indexed_through: u64, snapshot_through: u64) -> SourcePoints {
    let successor = if indexed_through < snapshot_through {
        Some(indexed_through + 1)
    } else {
        None
    };
    SourcePoints {
        start: turn,
        successor,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FollowingPoint {
    Absent,
    Turn { row: u64, turn: u64 },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnStart<'a> {
    pub turn: u64,
    pub origin_key: Option<&'a str>,
    pub model: Option<&'a str>,
    pub appended_at: &'a str,
}

// Rule — The exact recorded start and the next turn's own coordinate evidence bind the output.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == indexed_turn_source_rule(expected, first, following)))]
pub fn source_matches(
    expected: TurnStart<'_>,
    first: Option<TurnStart<'_>>,
    following: FollowingPoint,
) -> bool {
    let Some(first) = first else {
        return false;
    };
    first.turn == expected.turn
        && (match (first.origin_key, expected.origin_key) {
            (Some(first), Some(expected)) => first == expected,
            (None, None) => true,
            _ => false,
        })
        && (match (first.model, expected.model) {
            (Some(first), Some(expected)) => first == expected,
            (None, None) => true,
            _ => false,
        })
        && first.appended_at == expected.appended_at
        && match following {
            FollowingPoint::Absent => true,
            FollowingPoint::Turn { row, turn } => row == turn,
            FollowingPoint::Other => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct OutputFields {
    pub legacy_model_known: bool,
    pub usage_sequence: Option<u64>,
    pub terminal_sequence: Option<u64>,
    pub prewrite_sequence: Option<u64>,
}

// Rule — Usage must have a source coordinate. Keep each output field from its matching fact.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_turn_output_rule(has_usage, legacy_model_known, usage, terminal, prewrite, result)))]
pub fn output_metadata(
    has_usage: bool,
    legacy_model_known: bool,
    usage: Option<u64>,
    terminal: Option<u64>,
    prewrite: Option<u64>,
) -> Option<OutputFields> {
    if has_usage != usage.is_some() {
        return None;
    }
    Some(OutputFields {
        legacy_model_known,
        usage_sequence: usage,
        terminal_sequence: terminal,
        prewrite_sequence: prewrite,
    })
}

// Rule — Only a valid index can supply the certified extent for the retained turn facts.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires validate_index.requires((index,)),
        validate_index.ensures((index,), Ok(())) ==> validate_facts.requires((index, facts)),
        turn_validation_answers_once(index, facts, validate_index, validate_facts),
    ensures indexed_turn_validation_rule(index, facts, validate_index, validate_facts, result)
))]
pub fn validate_turn_evidence<'a, I, F, E>(
    index: &'a I,
    facts: &'a F,
    validate_index: impl FnOnce(&'a I) -> Result<(), E>,
    validate_facts: impl FnOnce(&'a I, &'a F) -> Result<(), E>,
) -> Result<(), E> {
    validate_index(index)?;
    validate_facts(index, facts)
}

// Rule — Keep a stored turn record unchanged. A missing one has only the caller's refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires refusal.requires(()),
        turn_refusal_answers_once(record, refusal),
    ensures indexed_turn_record_rule(record, refusal, result)
))]
pub fn required_turn_record<T, E>(record: Option<T>, refusal: impl FnOnce() -> E) -> Result<T, E> {
    match record {
        Some(record) => Ok(record),
        None => Err(refusal()),
    }
}
