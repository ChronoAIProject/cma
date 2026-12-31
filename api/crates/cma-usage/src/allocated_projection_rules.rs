//! Page, scanned row and cursor rules for the allocated usage projector.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_projection_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionPage<'a> {
    pub after: &'a str,
    pub complete: bool,
    pub limit: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures projection_page_rule(after, page)))]
pub fn projection_page(after: &str) -> ProjectionPage<'_> {
    ProjectionPage {
        after,
        complete: false,
        limit: 32,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionRow<'a> {
    pub after: &'a str,
    pub held: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures projection_row_rule(id, result, row)))]
pub fn projection_row<'a, E>(id: &'a str, result: &Result<bool, E>) -> ProjectionRow<'a> {
    ProjectionRow {
        after: id,
        held: result.is_err(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures projection_next_cursor_rule(result, next)))]
pub fn projection_next_cursor<T, E>(result: Result<T, E>) -> Option<T> {
    match result {
        Ok(after) => Some(after),
        Err(_) => None,
    }
}
