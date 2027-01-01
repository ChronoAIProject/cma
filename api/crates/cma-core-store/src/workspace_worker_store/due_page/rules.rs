//! Decide the bounds of one page of due Workspaces.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A page holds at least one row and at most the maximum. Every other size is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures due_page_limit_rule(requested, maximum, limit)))]
pub fn due_page_limit(requested: u16, maximum: u16) -> Option<u16> {
    if requested == 0 || requested > maximum {
        None
    } else {
        Some(requested)
    }
}

// Rule — Only a search without a position may use and renew what is known about an empty collection.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures due_page_start_rule(after, first)))]
pub fn search_starts_over(after: Option<(&str, &str)>) -> bool {
    after.is_none()
}

// Rule — Only the row that fills the page is the position of the next one.
#[cfg_attr(verus_keep_ghost, verus_spec(last => ensures due_page_end_rule(read, limit, last)))]
pub fn row_fills_the_page(read: usize, limit: u16) -> bool {
    limit > 0 && read == limit as usize - 1
}

// Rule — Only a search from the start ends without a read, and only when the collection is known to be empty.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures due_page_empty_rule(after, known_empty, ends)))]
pub fn search_is_empty(after: Option<(&str, &str)>, known_empty: bool) -> bool {
    search_starts_over(after) && known_empty
}
