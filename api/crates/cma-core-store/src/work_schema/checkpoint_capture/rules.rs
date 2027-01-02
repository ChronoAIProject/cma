//! Admission and identity checks for the predecessor's checkpoint record.

use crate::stored_value::rules::StoredValue;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_field_collision_rule(capture_id, started_at, result)))]
pub fn checkpoint_field_collision(capture_id: bool, started_at: bool) -> bool {
    capture_id || started_at
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_key_rule(key, result)))]
pub fn historical_checkpoint_key(key: &str) -> bool {
    key == "operation_id"
        || key == "generation"
        || key == "requested_at"
        || key == "writer_resume_token"
        || key == "writer_resume_generation"
}

// Rule — Check every original key before historical checkpoint authority is rewritten.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == historical_checkpoint_keys_rule(keys@)))]
pub fn historical_checkpoint_keys(keys: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            forall |i: int| 0 <= i < index ==> checkpoint_key_rule(#[trigger] keys@[i], true),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        if !historical_checkpoint_key(keys[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_number_rule(observed, result)))]
pub fn checkpoint_number_from_signed(observed: Option<i64>) -> Option<u64> {
    match observed {
        Some(value) if value >= 0 => Some(value as u64),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_generation_rule(observed, next, result)))]
pub fn retained_checkpoint_generation(observed: Option<u64>, next: Option<u64>) -> Option<u64> {
    match (observed, next) {
        (Some(generation), Some(bound)) if generation > 0 && generation < bound => Some(generation),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_resume_rule(observed, result)))]
pub fn checkpoint_resume_generation(observed: Option<Option<u64>>) -> Option<u64> {
    observed.unwrap_or(Some(0))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_identity_rule(observed, expected, result)))]
pub fn checkpoint_identity_matches(observed: &str, expected: &str) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_suffix_rule(generation, result)))]
pub fn checkpoint_has_writer_hold(generation: u64) -> bool {
    generation != 0
}

// Rule — Normalize only a present checkpoint document, with its exact stored next authority. Missing capture skips normalization and malformed capture refuses it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_capture_source_result(observed, result)))]
pub fn checkpoint_capture_source<T>(
    observed: Option<(Option<u64>, StoredValue<T>)>,
) -> Result<Option<(Option<u64>, T)>, &'static str> {
    match observed {
        Some((next_authority, StoredValue::Present(capture))) => {
            Ok(Some((next_authority, capture)))
        }
        Some((_, StoredValue::Malformed)) => Err("invalid historical checkpoint capture authority"),
        Some((_, StoredValue::Absent)) | None => Ok(None),
    }
}
