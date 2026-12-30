#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Append {
    AlreadyRecorded,
    At(u64),
    Exhausted,
}

// Rule — An identical retained failure adds no event. A new failure advances exactly one coordinate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_append_rule(duplicate, last, result)))]
pub fn retry_append(duplicate: bool, last: u64) -> Append {
    if duplicate {
        return Append::AlreadyRecorded;
    }
    match last.checked_add(1) {
        Some(next) => Append::At(next),
        None => Append::Exhausted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedMarker<'a> {
    pub operation: &'a str,
    pub fence: Option<i64>,
    pub sequence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredMarker<'a> {
    pub operation: Option<&'a str>,
    pub fence: Option<i64>,
    pub sequence: Option<i64>,
}

// Rule — Use retained retry evidence only for the same operation, encoded fence and published tail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_marker_rule(expected, stored, result)))]
pub fn marker_matches(expected: ExpectedMarker<'_>, stored: StoredMarker<'_>) -> bool {
    matches!(stored.operation, Some(operation) if operation == expected.operation)
        && stored.fence == expected.fence
        && stored.sequence == Some(expected.sequence)
}

// Rule — The retained normalized and raw witnesses must both belong to the current aggregate head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_witness_rule(normalized, raw, expected, certified, result)))]
pub fn witness_matches(normalized: bool, raw: bool, expected: u64, certified: u64) -> bool {
    normalized && raw && expected == certified
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Trusted<T> {
    Scan,
    Conflict,
    Reuse(T),
}

// Rule — Missing trusted evidence requires a scan. A mismatched retained tail refuses before scanning.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_history_rule(read, result)))]
pub fn reuse_summary<T>(read: Option<(bool, T)>) -> Trusted<T> {
    match read {
        None => Trusted::Scan,
        Some((false, _)) => Trusted::Conflict,
        Some((true, summary)) => Trusted::Reuse(summary),
    }
}
