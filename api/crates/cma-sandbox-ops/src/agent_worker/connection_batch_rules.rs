use crate::rules::requested_prefix;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_batch_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CONNECTION_SLICE_PAGE_SIZE: u16 = 32;

/// Rule — With migration active, visit one candidate at a time. Otherwise
/// allow only the contiguous requested prefix, bounded by the slice page size.
#[cfg_attr(verus_keep_ghost, verus_spec(size => ensures connection_visit_batch_rule(rows@, migration, size)))]
pub fn connection_visit_batch<T>(rows: &[(bool, T)], migration: bool) -> usize {
    if rows.is_empty() {
        return 0;
    }
    if migration || !rows[0].0 {
        return 1;
    }
    requested_prefix(rows, false).min(CONNECTION_SLICE_PAGE_SIZE as usize)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConnectionVisitDispatch {
    Empty,
    Single,
    Parallel(usize),
}

/// Rule — Run one visit directly, and only join a proved batch of two or more
/// visits. There is no visit when the remaining page is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(dispatch => ensures connection_visit_dispatch_rule(rows@, migration, dispatch)))]
pub fn connection_visit_dispatch<T>(
    rows: &[(bool, T)],
    migration: bool,
) -> ConnectionVisitDispatch {
    match connection_visit_batch(rows, migration) {
        0 => ConnectionVisitDispatch::Empty,
        1 => ConnectionVisitDispatch::Single,
        size => ConnectionVisitDispatch::Parallel(size),
    }
}
