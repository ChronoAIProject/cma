#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("collection_fields_spec.rs");

// Rule — Require the canonical lowercase hyphenated spelling of a non-nil UUID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == collection_operation_rule(value.spec_bytes())))]
pub fn valid_operation(value: &str) -> bool {
    crate::canonical_uuid::canonical_uuid(value)
}

// Rule — Permit identifiers of 1–256 UTF-8 bytes without control scalars, preserving edge whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == collection_identifier_rule(value@)))]
pub fn identifier(value: &str) -> bool {
    crate::bounded_text::valid(value, 256, false)
}

// Rule — Permit no cursor or 1–4096 UTF-8 bytes without control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == collection_cursor_rule(cursor)))]
pub fn cursor_valid(cursor: &Option<String>) -> bool {
    match cursor {
        None => true,
        Some(cursor) => crate::bounded_text::valid(cursor.as_str(), 4096, false),
    }
}
