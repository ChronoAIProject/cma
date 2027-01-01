#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_budget_spec.rs");

/// Charged bytes include the actual encoded length of the next row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    charge_row_rule(used, next, limit, result),
))]
pub fn charge_row(used: usize, next: usize, limit: usize) -> Option<usize> {
    let total = used.checked_add(next)?;
    if total > limit {
        return None;
    }
    Some(total)
}

/// The cursor must yield no row before the page cap runs out.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    scan_progress_rule(cursor_exhausted, next_page, page_limit, result),
))]
pub fn scan_progress(cursor_exhausted: bool, next_page: usize, page_limit: usize) -> ScanProgress {
    if cursor_exhausted {
        ScanProgress::Complete
    } else if next_page < page_limit {
        ScanProgress::Continue
    } else {
        ScanProgress::Limit
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ScanProgress {
    Complete,
    Continue,
    Limit,
}

#[cfg(test)]
#[path = "inventory_budget/tests.rs"]
mod tests;
