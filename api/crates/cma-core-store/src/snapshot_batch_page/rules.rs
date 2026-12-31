//! Plan bounded reads and classify the existing page envelopes.

use crate::snapshot_batched_children::rules::{child_envelope, ChildEnvelope};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageEnvelope {
    Sandbox,
    Child(ChildEnvelope),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_envelope_rule(tag, result)))]
pub fn page_envelope(tag: &str) -> PageEnvelope {
    if tag == "sandbox" {
        PageEnvelope::Sandbox
    } else {
        PageEnvelope::Child(child_envelope(tag))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures union_batch_size_rule(count, result)))]
pub fn union_batch_size(count: usize) -> Option<u32> {
    if count > ((u32::MAX - 64) / 16) as usize {
        None
    } else {
        Some(count as u32 * 16 + 64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InventoryPageWindow {
    pub query_limit: i64,
    pub cursor_batch: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_window_rule(limit, maximum, result)))]
pub fn inventory_window(limit: u16, maximum: u16) -> Option<InventoryPageWindow> {
    if limit == 0 || limit > maximum {
        None
    } else {
        Some(InventoryPageWindow {
            query_limit: i64::from(limit) + 1,
            cursor_batch: u32::from(limit) + 2,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_continuation_rule(rows, limit, result)))]
pub fn inventory_has_next(rows: usize, limit: u16) -> bool {
    rows > usize::from(limit)
}

// MongoDB 8.0 document_source_lookup.cpp:608 bounds the intermediate $lookup document.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const LOOKUP_INTERMEDIATE_SIZE_LIMIT: i32 = 4568;

// MongoDB 8.0 error_codes.yml:563 defines BSONObjectTooLarge.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const BSON_OBJECT_TOO_LARGE: i32 = 10334;

// MongoDB 8.0 update_stage.cpp:335 rejects an update past the BSON user document limit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const UPDATE_BSON_SIZE_LIMIT: i32 = 17419;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bson_size_fallback_rule(command_code, result)))]
pub fn uses_bson_size_fallback(command_code: Option<i32>) -> bool {
    matches!(
        command_code,
        Some(LOOKUP_INTERMEDIATE_SIZE_LIMIT | BSON_OBJECT_TOO_LARGE | UPDATE_BSON_SIZE_LIMIT)
    )
}

/// Without a stored parent no child query is sent.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures children_read_rule(parents, read)))]
pub fn children_are_read(parents: usize) -> bool {
    parents > 0
}
