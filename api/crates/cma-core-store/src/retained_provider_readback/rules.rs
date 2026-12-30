//! Exact persisted counter rules for Pause and Revive provider readback.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredCounter {
    Missing,
    InvalidType,
    Signed(i64),
}

/// Older rows without an attempt represent attempt zero. Generation is required.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures retained_provider_counter_binding(attempt, generation, expected_attempt, expected_generation, accepted)))]
pub fn retained_provider_counters_match(
    attempt: StoredCounter,
    generation: StoredCounter,
    expected_attempt: u32,
    expected_generation: u64,
) -> bool {
    let attempt = match attempt {
        StoredCounter::Missing => 0,
        StoredCounter::Signed(value) if value >= 0 => value as u64,
        _ => return false,
    };
    match generation {
        StoredCounter::Signed(value) if value >= 0 => {
            attempt == expected_attempt as u64 && value as u64 == expected_generation
        }
        _ => false,
    }
}
