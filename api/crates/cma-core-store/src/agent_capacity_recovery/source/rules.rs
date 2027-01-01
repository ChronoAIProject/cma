//! Choose the captured rows that prove the failure of a recovery.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — One position is proved by exactly one captured row.
#[cfg_attr(verus_keep_ghost, verus_spec(anchor => ensures recovery_anchor_rule(rows, anchor)))]
pub fn single_anchor<T>(rows: &[T]) -> Option<&T> {
    if rows.len() == 1 {
        Some(&rows[0])
    } else {
        None
    }
}

// Rule — A receipt ends with the failed turn and the status change after it.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures recovery_terminal_rows_rule(rows, found)))]
pub fn terminal_rows(rows: usize) -> Option<(usize, usize)> {
    if rows >= 2 {
        Some((rows - 2, rows - 1))
    } else {
        None
    }
}

// Rule — Evidence for the named Sandbox requires segments with a stored format or a newer schema.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures segment_route_predicate(asked, sandbox, format_present, legacy_schema, accepted)))]
pub fn segment_route_evidence(
    asked: &str,
    sandbox: Option<&str>,
    format_present: bool,
    legacy_schema: bool,
) -> bool {
    match sandbox {
        Some(sandbox) => sandbox == asked && (format_present || !legacy_schema),
        None => false,
    }
}
