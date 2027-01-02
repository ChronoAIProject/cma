//! Decide whether a saved cursor still describes the current erasure scan.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("progress_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CursorScope<'a> {
    pub catalog_digest: &'a str,
    pub billing_enabled: Option<bool>,
    pub collection: Option<&'a str>,
    pub indexed: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(reuse =>
    ensures account_cursor_scope_rule(saved, current, contexts_match, subjects_match, operation, operations, reuse),
))]
pub fn reuse_cursor(
    saved: CursorScope<'_>,
    current: CursorScope<'_>,
    contexts_match: Option<bool>,
    subjects_match: bool,
    operation: usize,
    operations: usize,
) -> bool {
    let same_collection = match (saved.collection, current.collection) {
        (Some(previous), Some(next)) => previous == next,
        (None, None) => true,
        _ => false,
    };
    contexts_match != Some(false)
        && subjects_match
        && saved.catalog_digest == current.catalog_digest
        && saved.billing_enabled == current.billing_enabled
        && same_collection
        && saved.indexed == current.indexed
        && operation <= operations
}
