//! Validation of the durable source binding before media attestation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("media_source_policy_spec.rs");

// Rule — Attestation needs an expiry beyond the observed second and a nonzero generation when supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_source_window(expiry, now, generation, result)))]
pub fn source_window_is_current(expiry: i64, now: u64, generation: Option<u64>) -> bool {
    expiry > 0 && (expiry as u64) > now && generation != Some(0)
}

// Rule — A continuation must attach to a directly admitted, revisioned binding event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_parent_source(has_continuation, external_event, revision, authority@, result)))]
pub fn parent_source_is_valid(
    has_continuation: bool,
    external_event: bool,
    revision: Option<u64>,
    authority: &[u8],
) -> bool {
    let prefix = [b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    !has_continuation
        && external_event
        && matches!(revision, Some(revision) if revision != 0)
        && authority.starts_with(&prefix)
}
