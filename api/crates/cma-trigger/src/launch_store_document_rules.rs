//! Plain-data checks for Launch BSON projections.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("launch_store_document_rules_spec.rs");

// Rule — A retained Launch event is numbered from one.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures event_sequence_positive_result(sequence, r)))]
pub fn event_sequence_positive(sequence: u64) -> bool {
    sequence != 0
}

// Rule — A stored text projection must contain the exact retained value.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures stored_text_field_result(observed, expected, r)))]
pub fn stored_text_field_matches(observed: Option<&str>, expected: &str) -> bool {
    matches!(observed, Some(actual) if actual == expected)
}

// Rule — A stored integer projection must contain the exact retained value.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures stored_integer_field_result(observed, expected, r)))]
pub fn stored_integer_field_matches(observed: Option<i64>, expected: i64) -> bool {
    observed == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredHomeCapacity {
    Missing,
    Flag(bool),
    InvalidType,
}

// Rule — A missing legacy marker means no admission. A retained marker can only assert admission.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures home_capacity_marker_result(observed, r)))]
pub fn home_capacity_marker(observed: StoredHomeCapacity) -> Option<bool> {
    match observed {
        StoredHomeCapacity::Missing => Some(false),
        StoredHomeCapacity::Flag(true) => Some(true),
        StoredHomeCapacity::Flag(false) | StoredHomeCapacity::InvalidType => None,
    }
}
