//! Encoded publication projection and evidence limits.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("limits_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_PROJECTION_BYTES: usize = 256 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_EVIDENCE_UPSERTS: usize = 64 * 5;

// Rule — Accept only an encoded projection or evidence row at most 256 KiB.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_projection_bytes_rule(encoded, allowed)))]
pub fn bytes_allowed(encoded: Option<usize>) -> bool {
    match encoded {
        Some(bytes) => bytes <= MAX_PROJECTION_BYTES,
        None => false,
    }
}

// Rule — Allow at most 320 distinct evidence upserts.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_projection_evidence_rows_rule(rows, allowed)))]
pub fn evidence_rows_allowed(rows: usize) -> bool {
    rows <= MAX_EVIDENCE_UPSERTS
}
