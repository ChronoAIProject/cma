use crate::stored_value::StoredValue;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Owner review covers unfinished, dispatched commands whose retained evidence requests review.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures review_eligible_rule(terminal, dispatched, marked, result)))]
pub fn eligible(terminal: bool, dispatched: bool, marked: bool) -> bool {
    !terminal && dispatched && marked
}

// Rule — Only the exact stored operation can enter review. Malformed evidence refuses the page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures review_operation_rule(parked, dispatched, result)))]
pub fn exact_operation(parked: StoredValue<i64>, dispatched: Option<u64>) -> Result<bool, ()> {
    match (parked, dispatched) {
        (StoredValue::Malformed, _) => Err(()),
        (StoredValue::Present(parked), Some(dispatched)) => Ok(parked >= 0 && parked as u64 == dispatched),
        _ => Ok(false),
    }
}

// Rule — A lookahead row yields the last scanned coordinate, including a row filtered out of the response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures review_resume_rule(scanned, limit, last, result)))]
pub fn resume(scanned: usize, limit: usize, last: Option<u64>) -> Option<u64> {
    if scanned > limit {
        last
    } else {
        None
    }
}

// Rule — Inspect exactly the requested prefix, bounded by the actual row count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures review_window_rule(rows, limit, result)))]
pub fn scan_count(rows: usize, limit: usize) -> usize {
    if rows < limit {
        rows
    } else {
        limit
    }
}

/// Row fields, marker fields and compared values of the persisted review filter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReviewCandidates {
    pub owner_kind: (&'static str, &'static str),
    pub status: (&'static str, &'static str, [&'static str; 3]),
    pub response: (&'static str, &'static str, &'static str),
    pub version: (&'static str, i32),
    pub parked: (&'static str, bool),
    pub reason: (&'static str, &'static str),
}

// Rule — Review candidates are dispatched commands of a person with a response and a permanent park for invalid evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(candidates => ensures review_candidates_rule(candidates)))]
pub fn review_candidates() -> ReviewCandidates {
    ReviewCandidates {
        owner_kind: ("record.receipt.envelope.owner.kind", "person"),
        status: (
            "status",
            "$in",
            super::super::command_row_rules::dispatched_statuses(),
        ),
        response: ("response_id", "$type", "string"),
        version: ("version", 1),
        parked: ("parked", true),
        reason: ("reason", "invalid_evidence"),
    }
}
