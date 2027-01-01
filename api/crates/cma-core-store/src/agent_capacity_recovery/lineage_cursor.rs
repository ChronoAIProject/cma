//! Strict ordering of observed Sandbox child identifiers across pages.

use crate::agent_log_segments::writer_projection::rows::compare_key_bytes;
use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lineage_cursor_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_lineage_cursor_rule(previous, current, valid)))]
pub fn recovery_lineage_cursor_advances(previous: Option<&[u8]>, current: &[u8]) -> bool {
    match previous {
        None => true,
        Some(prior) => matches!(compare_key_bytes(prior, current), Ordering::Less),
    }
}
