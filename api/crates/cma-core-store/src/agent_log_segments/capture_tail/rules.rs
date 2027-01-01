#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LatestAnchor {
    Active { position: i64, first: i64 },
    Sealed(i64),
}

/// Resolve the original latest point against its active proof or containing Seal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures capture_latest_anchor_rule(last, active_start, result),
))]
pub fn latest_anchor(last: i64, active_start: i64) -> LatestAnchor {
    if last >= active_start {
        LatestAnchor::Active {
            position: last,
            first: active_start,
        }
    } else {
        LatestAnchor::Sealed(last)
    }
}

/// The decoded latest point must belong to the Agent and match its conversation length.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures capture_latest_identity_rule(agent, stored, expected, sequence, result),
))]
pub fn latest_identity(agent: &str, stored: &str, expected: u64, sequence: u64) -> bool {
    agent == stored && sequence == expected
}

/// Allow the preview cursor to observe the first row past the active entry limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures capture_preview_count_rule(limit, result),
))]
pub fn preview_count(limit: usize) -> Option<usize> {
    limit.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LatestAfterScan<Row> {
    Keep(Option<Row>),
    Read,
}

/// An empty active segment can still have a latest row in a sealed segment.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures capture_latest_after_scan_rule(latest, last, result),
))]
pub fn latest_after_scan<Row>(latest: Option<Row>, last: u64) -> LatestAfterScan<Row> {
    match latest {
        None if last > 0 => LatestAfterScan::Read,
        row => LatestAfterScan::Keep(row),
    }
}
