#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PageSide {
    Sealed(i64),
    Active,
    Complete,
}

/// Walk sealed rows before the active boundary. An empty page still checks the tail.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures segment_page_side_rule(after, end, next, active_start, result),
))]
pub fn page_side(after: i64, end: i64, next: i64, active_start: i64) -> PageSide {
    if next <= end && next < active_start {
        PageSide::Sealed(next)
    } else if next <= end || after == end {
        PageSide::Active
    } else {
        PageSide::Complete
    }
}

/// End a sealed scan at the earliest of the requested cutoff and the seal's end.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures segment_sealed_scan_end_rule(end, sealed_through, result),
))]
pub fn sealed_scan_end(end: i64, sealed_through: i64) -> i64 {
    end.min(sealed_through)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActiveScan<Proof> {
    Skip,
    Witness {
        position: i64,
        proof_start: i64,
        proof: Proof,
    },
    ProvedPage {
        start: i64,
        end: i64,
        proof_start: i64,
        proof: Proof,
    },
    Full {
        start: i64,
        end: i64,
    },
    Empty,
}

/// Use an active proof for just the requested rows, or charge the full original tail.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures segment_active_scan_rule(next, end, active_start, last, count, proof, result),
))]
pub fn active_scan<Proof>(
    next: i64,
    end: i64,
    active_start: i64,
    last: i64,
    count: i64,
    proof: Option<Proof>,
) -> ActiveScan<Proof> {
    match proof {
        Some(proof) if count > 0 && next <= end => ActiveScan::ProvedPage {
            start: next,
            end,
            proof_start: active_start,
            proof,
        },
        Some(proof) if count > 0 => ActiveScan::Witness {
            position: last,
            proof_start: active_start,
            proof,
        },
        Some(_) => ActiveScan::Skip,
        None if count == 0 => ActiveScan::Empty,
        None => ActiveScan::Full {
            start: active_start,
            end: last,
        },
    }
}

/// An uncertified tail is complete only at the exact recorded byte count.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures segment_active_byte_count_rule(observed, stored, result),
))]
pub fn active_byte_count_matches(observed: i64, stored: i64) -> bool {
    observed == stored
}
