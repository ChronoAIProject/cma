//! Bounds of one page of the owner's votes on the messages of an Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("feedback_page_spec.rs");

// Rule — A feedback page holds between 1 and 200 rows.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures feedback_page_limit_rule(limit, valid),
))]
pub fn valid_feedback_page_limit(limit: u16) -> bool {
    0 < limit && limit <= 200
}

// Rule — The store returns at most one row beyond the limit, and that extra row means that another page follows.
#[cfg_attr(verus_keep_ghost, verus_spec(more =>
    ensures feedback_page_more_rule(returned, limit, more),
))]
pub fn feedback_page_more(returned: usize, limit: u16) -> Option<bool> {
    let limit = limit as usize;
    if returned <= limit {
        Some(false)
    } else if returned - limit == 1 {
        Some(true)
    } else {
        None
    }
}

// Rule — Votes are listed in strict message order, after the page position and within the log head.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures feedback_page_row_rule(previous, sequence, through, valid),
))]
pub fn valid_feedback_page_row(previous: u64, sequence: u64, through: u64) -> bool {
    previous < sequence && sequence <= through
}
