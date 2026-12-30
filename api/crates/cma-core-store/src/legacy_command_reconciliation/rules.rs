#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only a later message with an immediately following turn can use a trusted prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_bounded_rule(message, first, dispatch, turn, head, result)))]
pub fn bounded_prefix(message: bool, first: bool, dispatch: u64, turn: u64, head: u64) -> bool {
    message && !first && dispatch.checked_add(1) == Some(turn) && dispatch <= head
}

// Rule — Each observed row must be exactly the next point in the captured interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_sequence_rule(expected, observed, result)))]
pub fn sequence_matches(expected: Option<u64>, observed: u64) -> bool {
    expected == Some(observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PointAction {
    Contradiction(u64),
    Feed,
    Skip,
}

// Rule — A contradictory dispatch or turn point remains evidence even after an earlier fold error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_point_rule(prior, sequence, wrong_dispatch, wrong_turn, unusable, result)))]
pub fn observe_point(
    prior: Option<u64>,
    sequence: u64,
    wrong_dispatch: bool,
    wrong_turn: bool,
    unusable: bool,
) -> PointAction {
    if let Some(first) = prior {
        PointAction::Contradiction(first)
    } else if wrong_dispatch || wrong_turn {
        PointAction::Contradiction(sequence)
    } else if unusable {
        PointAction::Skip
    } else {
        PointAction::Feed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EvidenceResult {
    Contradiction(u64),
    Unavailable,
    Complete,
}

// Rule — Return the first recorded contradictory coordinate before reporting unusable evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_result_rule(contradiction, unusable, result)))]
pub fn evidence_result(contradiction: Option<u64>, unusable: bool) -> EvidenceResult {
    match contradiction {
        Some(sequence) => EvidenceResult::Contradiction(sequence),
        None if unusable => EvidenceResult::Unavailable,
        None => EvidenceResult::Complete,
    }
}
