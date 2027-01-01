//! Bounded same-session enumeration of Sandbox children.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lineage_bounds_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineagePage {
    Complete,
    Continue,
    Oversized,
}

#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures recovery_lineage_page_rule(rows, limit, page)))]
pub fn recovery_lineage_page(rows: usize, limit: usize) -> LineagePage {
    if rows < limit {
        LineagePage::Complete
    } else if rows == limit {
        LineagePage::Continue
    } else {
        LineagePage::Oversized
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures recovery_lineage_budget_rule(count, bytes, size, max_children, max_bytes, next)))]
pub fn recovery_lineage_budget_step(
    count: usize,
    bytes: usize,
    size: usize,
    max_children: usize,
    max_bytes: usize,
) -> Option<(usize, usize)> {
    let total = bytes.checked_add(size)?;
    if count >= max_children || total > max_bytes {
        return None;
    }
    Some((count + 1, total))
}
