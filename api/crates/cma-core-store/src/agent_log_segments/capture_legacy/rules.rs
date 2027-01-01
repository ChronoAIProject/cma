#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The full legacy capture must fit in one physical segment.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_capture_admission_rule(through, max, result),
))]
pub fn admits_full_capture(through: u64, max: u64) -> bool {
    through <= max
}

/// Advance only for the next original row of the captured Agent and interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_capture_row_rule(agent, observed, count, sequence, through, max, result),
))]
pub fn capture_row(
    agent: &str,
    observed: &str,
    count: i64,
    sequence: u64,
    through: u64,
    max: i64,
) -> Option<i64> {
    let next = count.checked_add(1)?;
    if next < 0 || next > max || agent != observed || sequence != next as u64 || sequence > through
    {
        return None;
    }
    Some(next)
}

/// A complete capture includes every row through the retained conversation position.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_capture_complete_rule(count, through, result),
))]
pub fn capture_complete(count: i64, through: u64) -> bool {
    count >= 0 && count as u64 == through
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Generation {
    Opened(u64),
    Retired(u64),
    Other,
}

/// Keep the maximum observed opening and retirement generations independently.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_capture_generation_rule(opened, retired, event, result),
))]
pub fn observe_generation(opened: u64, retired: u64, event: Generation) -> (u64, u64) {
    match event {
        Generation::Opened(value) => (opened.max(value), retired),
        Generation::Retired(value) => (opened, retired.max(value)),
        Generation::Other => (opened, retired),
    }
}

/// Report the exact encoded size of a returned row and nothing at the end of the scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_observed_row_rule(row, result),
))]
pub fn observed_bytes(row: Option<&[u8]>) -> Option<usize> {
    match row {
        Some(bytes) => Some(bytes.len()),
        None => None,
    }
}
