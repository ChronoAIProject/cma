#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Locate a source row relative to the original first position of its proof.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures segment_leaf_offset_rule(position, first, result),
))]
pub fn leaf_offset(position: i64, first: i64) -> Option<i64> {
    position.checked_sub(first)
}

/// Advance the original signed source coordinate.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures segment_next_position_rule(position, result),
))]
pub fn next_position(position: i64) -> Option<i64> {
    position.checked_add(1)
}

/// The cursor must finish immediately after the last admitted row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures segment_scan_complete_rule(next, terminal, result),
))]
pub fn scan_complete(next: i64, terminal: i64) -> bool {
    terminal.checked_add(1) == Some(next)
}
