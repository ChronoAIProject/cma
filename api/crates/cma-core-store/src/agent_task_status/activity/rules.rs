//! Decide which looked-up log rows count as activity evidence.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What one lookup returned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceRow {
    Absent,
    One,
    Refused,
}

// Rule — Evidence counts only when the row was read at the head of the supplied Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_row_rule(stored, head, result)))]
pub fn activity_row_current(stored: Option<i64>, head: i64) -> bool {
    match stored {
        Some(stored) => stored == head,
        None => false,
    }
}

// Rule — A lookup returns no row or exactly one document; anything else is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_row_rule(rows, document, result)))]
pub fn evidence_row(rows: usize, document: bool) -> EvidenceRow {
    match rows {
        0 => EvidenceRow::Absent,
        1 if document => EvidenceRow::One,
        _ => EvidenceRow::Refused,
    }
}

// Rule — The start must belong to this Agent and turn and lie within the head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_start_rule(row, agent, result)))]
pub fn active_start_matches(row: (&str, u64, Option<u64>), agent: (&str, u64, u64)) -> bool {
    let turn = match row.2 {
        Some(started) => started == agent.2,
        None => false,
    };
    row.0 == agent.0 && row.1 <= agent.1 && turn
}

// Rule — The activity must exist, and the gap and the start must be known, also when they are known to be absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_evidence_rule(activity, gap, start, result)))]
pub fn activity_evidence<T>(
    activity: Option<Option<T>>,
    gap: Option<Option<T>>,
    start: Option<Option<T>>,
) -> Option<(T, Option<T>, Option<T>)> {
    match (activity, gap, start) {
        (Some(Some(activity)), Some(gap), Some(start)) => Some((activity, gap, start)),
        _ => None,
    }
}
