//! Which rows make one page of open commands.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::agent_access_requests::collections::bytes_precede;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageRows {
    Complete,
    /// One more row was read than the page holds. The page ends with this row.
    EndsAt(usize),
    TooMany,
}

// Rule — A store reads at most one row more than the page holds. That row only shows that the page goes on after its last row; more rows are refused.
#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures page_rows_rule(limit, rows, page)))]
pub fn page_rows(limit: u16, rows: usize) -> PageRows {
    let limit = limit as usize;
    if rows <= limit {
        PageRows::Complete
    } else if limit > 0 && rows - limit == 1 {
        PageRows::EndsAt(limit - 1)
    } else {
        PageRows::TooMany
    }
}

// Rule — A page holds only commands that have not ended, each with an ID after the one before it and after the cursor. The IDs are compared in the order of their stored texts.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures page_row_rule(ended, previous, id, next)))]
pub fn row_is_next(ended: bool, previous: Option<&str>, id: &str) -> bool {
    if ended {
        return false;
    }
    match previous {
        None => true,
        Some(previous) => bytes_precede(previous.as_bytes(), id.as_bytes()),
    }
}
