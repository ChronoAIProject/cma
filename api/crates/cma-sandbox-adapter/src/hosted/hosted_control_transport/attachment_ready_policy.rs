//! Check retained Ready evidence before using it to pin the original stream.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attachment_ready_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_ready_text_rule(length, result)))]
pub fn retained_ready_text_allowed(length: Option<usize>) -> bool {
    matches!(length, Some(length) if length <= 4096)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_ready_evidence_rule(stream, expected, acknowledged, first, observed, digest, result)))]
pub fn retained_ready_evidence_allowed(
    stream: u128,
    expected: Option<u128>,
    acknowledged: u64,
    first: u64,
    observed: u64,
    digest: Option<&str>,
) -> bool {
    if stream == 0 || matches!(expected, Some(value) if value != stream) {
        return false;
    }
    if acknowledged.checked_add(1) != Some(first) || acknowledged > observed {
        return false;
    }
    match digest {
        None => acknowledged == 0,
        Some(digest) => acknowledged != 0 && cma_runtime_wire::provider_finality::digest(digest),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_ready_cursor_rule(confirmed, observed, first, result)))]
pub fn retained_ready_cursor(confirmed: u128, observed: Option<u128>, first: u64) -> Option<u64> {
    if observed == Some(confirmed) {
        first.checked_sub(1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pinned_ready_stream_rule(held, reported, result)))]
pub fn pinned_ready_stream_matches(held: u128, reported: u128) -> bool {
    held == reported
}
