#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_rules_spec.rs");

/// The existing unguarded records also accept a caller without a generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_generation_submission_rule(current, expected, guarded, result)))]
pub fn binding_generation_is_current(current: u64, expected: Option<u64>, guarded: bool) -> bool {
    match expected {
        Some(generation) => generation == current,
        None => !guarded,
    }
}

/// Preserve the original byte limit and exclusion of ASCII space and controls.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_credential_bytes_rule(bytes@, result)))]
pub fn binding_credential_bytes_valid(bytes: &[u8]) -> bool {
    (1..=4096).contains(&bytes.len())
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == (*byte >= 33 && *byte != 127)))]
            |byte| !byte.is_ascii_whitespace() && !byte.is_ascii_control(),
        )
}

/// A preparation proof is valid for at most seven days.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_preparation_window_rule(start, end, result)))]
pub fn binding_preparation_window_valid(start: i64, end: i64) -> bool {
    start > 0 && end > start && end.saturating_sub(start) <= 7 * 86_400
}

/// Test the supplied instant within the retained half-open interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_preparation_current_rule(start, end, now, result)))]
pub fn binding_preparation_is_current(start: i64, end: i64, now: i64) -> bool {
    start <= now && now < end
}
