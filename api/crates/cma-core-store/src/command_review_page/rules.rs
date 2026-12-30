#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Read one lookahead row inside the supported page size and BSON cursor range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures review_scan_rule(maximum, limit, after, result)))]
pub fn scan(maximum: u16, limit: usize, after: u64) -> Option<(i64, i64)> {
    if limit == 0 || limit > maximum as usize || after > i64::MAX as u64 {
        None
    } else {
        Some((after as i64, limit as i64 + 1))
    }
}

// Rule — Owner review covers unfinished, dispatched commands whose retained evidence requests review.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures review_eligible_rule(terminal, dispatched, marked, result)))]
pub fn eligible(terminal: bool, dispatched: bool, marked: bool) -> bool {
    !terminal && dispatched && marked
}

// Rule — A scope-qualified parked marker must identify the command's exact dispatched operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures review_operation_rule(parked, dispatched, result)))]
pub fn exact_operation(parked: Option<i64>, dispatched: Option<u64>) -> bool {
    match (parked, dispatched) {
        (Some(parked), Some(dispatched)) => parked >= 0 && parked as u64 == dispatched,
        _ => false,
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
