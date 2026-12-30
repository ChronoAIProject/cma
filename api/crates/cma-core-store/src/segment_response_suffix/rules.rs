#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SuffixAdmission<T> {
    Skip,
    Conflict,
    Extend { turn: u64, after: u64, tail: T },
}

// Rule — Extend only a retained tail from the same Agent and a strictly later head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suffix_admission_rule(enabled, original_turn, retained, through, agent, head, result)))]
pub fn suffix_admission<T>(
    enabled: bool,
    original_turn: Option<u64>,
    retained: Option<(&str, u64, T)>,
    through: u64,
    agent: &str,
    head: u64,
) -> SuffixAdmission<T> {
    if !enabled {
        return SuffixAdmission::Skip;
    }
    let (Some(turn), Some((tail_agent, sequence, tail))) = (original_turn, retained) else {
        return SuffixAdmission::Skip;
    };
    if turn == 0 || sequence < turn || sequence > through || tail_agent != agent || through >= head
    {
        return SuffixAdmission::Conflict;
    }
    SuffixAdmission::Extend {
        turn,
        after: sequence - 1,
        tail,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SuffixRange {
    Closed(u64),
    Lookup(u64),
    Fallback,
}

// Rule — A captured next turn ends the old window. Otherwise search only the certified budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suffix_range_rule(turn, tail, tail_starts_turn, head, distance, result)))]
pub fn suffix_range(
    turn: u64,
    tail: u64,
    tail_starts_turn: bool,
    head: u64,
    distance: u64,
) -> SuffixRange {
    if tail > turn && tail_starts_turn {
        return SuffixRange::Closed(tail);
    }
    let budget = turn.saturating_add(distance);
    let bound = if head <= budget { head } else { budget };
    if tail > bound {
        SuffixRange::Fallback
    } else {
        SuffixRange::Lookup(bound)
    }
}

// Rule — A missing next turn is conclusive only if the lookup covered the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suffix_boundary_rule(next, bound, head, result)))]
pub fn suffix_boundary(next: Option<u64>, bound: u64, head: u64) -> Option<u64> {
    match next {
        Some(next) => Some(next),
        None if bound == head => Some(bound),
        None => None,
    }
}

// Rule — Accept the extension only within both the row and BSON byte budgets.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == suffix_budget_rule(rows, bytes, row_limit, byte_limit)))]
pub fn within_budget(rows: usize, bytes: usize, row_limit: usize, byte_limit: usize) -> bool {
    rows <= row_limit && bytes <= byte_limit
}
