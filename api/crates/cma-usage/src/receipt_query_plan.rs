#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_query_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptWindowQuery {
    pub point_ms: i64,
    pub legacy_second: i64,
    pub earliest_start_ms: i64,
}

/// Preserve the original point lookup in both measured evidence collections.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures receipt_window_query_rule(at_ms, result)
))]
pub fn receipt_window_query(at_ms: u64) -> Option<ReceiptWindowQuery> {
    if at_ms > i64::MAX as u64 {
        return None;
    }
    let point_ms = at_ms as i64;
    Some(ReceiptWindowQuery {
        point_ms,
        legacy_second: point_ms / 1000,
        earliest_start_ms: point_ms - 900_000,
    })
}

/// The newest matching position in the retained order, including duplicates.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures receipt_history_position_rule(history@, requested, result)
))]
pub fn receipt_history_position(history: &[u64], requested: Option<u64>) -> Option<usize> {
    let mut cursor = history.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            cursor <= history.len(),
            forall |index: int| cursor <= index < history.len() ==>
                !receipt_revision_matches(requested, #[trigger] history@[index]),
        decreases cursor,
    ))]
    while cursor > 0 {
        cursor -= 1;
        match requested {
            Some(revision) if revision != history[cursor] => {}
            _ => return Some(cursor),
        }
    }
    None
}

#[cfg(test)]
#[path = "receipt_query_plan_tests.rs"]
mod tests;
