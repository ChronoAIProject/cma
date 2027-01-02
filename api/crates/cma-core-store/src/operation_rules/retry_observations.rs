//! Compare the two raw retained retry digest observations.

use super::control_retry_rules::control_retry_hash_matches;
use crate::legacy_sandbox::rules::ordinary_decoded_row;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_observations_spec.rs");

// Rule — The two successfully decoded Generic digests and the published head must all match exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    control_retry_observed_hash_result(digest, expected_digest, raw_head, expected_head, head, sequence, accepted),
))]
pub fn control_retry_observed_hash<E>(
    digest: Result<&[u8], E>,
    expected_digest: &[u8],
    raw_head: Result<&[u8], E>,
    expected_head: &[u8],
    head: u64,
    sequence: u64,
) -> bool {
    let digest = match ordinary_decoded_row(digest) {
        Some(bytes) => Some((true, bytes)),
        None => None,
    };
    control_retry_hash_matches(
        digest,
        expected_digest,
        ordinary_decoded_row(raw_head),
        expected_head,
        head,
        sequence,
    )
}
