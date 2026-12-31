//! Convert the owner review page bounds to MongoDB's signed cursor and limit.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("command_review_bounds_spec.rs");

// Rule — Use the exact signed cursor and fetch one row beyond the requested page.
#[cfg_attr(verus_keep_ghost, verus_spec(bounds => ensures command_review_page_bounds_rule(after, requested, maximum, bounds)))]
pub fn review_page_bounds(after: u64, requested: usize, maximum: usize) -> Option<(i64, i64)> {
    if requested == 0
        || requested > maximum
        || requested as u128 >= i64::MAX as u128
        || after > i64::MAX as u64
    {
        return None;
    }
    Some((after as i64, requested as i64 + 1))
}
