//! Pagination decisions for retained Launch events.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("launch_store_event_log_rules_spec.rs");

// Rule — The page size must be positive and no larger than the configured maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_page_limit_result(requested, maximum, r)))]
pub fn event_page_limit_valid(requested: u16, maximum: u16) -> bool {
    0 < requested && requested <= maximum
}

// Rule — Reject a cursor beyond the retained head. Otherwise return the number
// of events after the cursor, bounded by the requested page size.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_page_count_result(head, after, limit, r)))]
pub fn event_page_count(head: u64, after: u64, limit: u16) -> Option<u64> {
    match head.checked_sub(after) {
        Some(remaining) => Some(remaining.min(u64::from(limit))),
        None => None,
    }
}
