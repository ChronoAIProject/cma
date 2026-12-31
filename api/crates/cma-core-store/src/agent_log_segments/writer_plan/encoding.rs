//! Row identity and BSON byte bounds for encoded Agent log batches.

use super::{capacity::DELETE, rollover::MAX_APPEND_BATCH};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("encoding_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const DOCUMENT_BYTES: usize = 16 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const MAX_ENCODED_SEQUENCE: i64 = 9_007_199_254_740_991;

// Rule — Bind each permitted batch position to the original Agent and sequence, with Created exactly at sequence one.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures writer_row_identity(writer, agent, last, offset, sequence, created, accepted)))]
pub fn row_matches(
    writer: &str,
    agent: &str,
    last: i64,
    offset: usize,
    sequence: u64,
    created: bool,
) -> bool {
    if offset >= MAX_APPEND_BATCH {
        return false;
    }
    let Some(expected) = last.checked_add(offset as i64 + 1) else {
        return false;
    };
    expected >= 0
        && expected <= MAX_ENCODED_SEQUENCE
        && writer == agent
        && sequence == expected as u64
        && created == (expected == 1)
}

// Rule — Refuse a BSON document above 16 MiB or a total above the physical segment limit. Return the exact sum on success.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_encoded_total(prior, row_bytes, result)))]
pub fn encoded_total(prior: i64, row_bytes: usize) -> Option<i64> {
    if row_bytes > DOCUMENT_BYTES {
        return None;
    }
    let total = prior.checked_add(row_bytes as i64)?;
    if total > DELETE.1 as i64 {
        return None;
    }
    Some(total)
}
