//! Agreement between an answer's retained reference and a fresh read.

use crate::media::OPAQUE;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_integrity_spec.rs");

/// Metadata fields that must agree with the retained answer reference.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DeliverableIdentity<'a> {
    pub name: &'a str,
    pub media_type: &'a str,
    pub size_bytes: u64,
    pub sha256: &'a str,
}

/// Rule — Every metadata field must agree with the retained reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_metadata_result(expected, observed, result)))]
pub fn deliverable_metadata_agrees(
    expected: DeliverableIdentity<'_>,
    observed: DeliverableIdentity<'_>,
) -> bool {
    expected.name == observed.name
        && expected.media_type == observed.media_type
        && expected.size_bytes == observed.size_bytes
        && expected.sha256 == observed.sha256
}

/// Rule — Hashing is necessary only when the received byte count matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_length_result(expected_size, observed_size, result)))]
pub fn deliverable_length_agrees(expected_size: u64, observed_size: u64) -> bool {
    expected_size == observed_size
}

/// Rule — The computed digest must equal the retained digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_payload_result(expected_sha256, observed_sha256, result)))]
pub fn deliverable_payload_agrees(expected_sha256: &str, observed_sha256: &str) -> bool {
    expected_sha256 == observed_sha256
}

/// Rule — Check the retained length before hashing those same bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires bytes@.len() == expected_size ==> digest.requires((bytes,)) && unique_deliverable_digest(bytes, digest),
    ensures deliverable_bytes_result(expected_size, expected_sha256, bytes, digest, result)
))]
pub fn deliverable_bytes_agree<'a, F: FnOnce(&'a [u8]) -> String>(
    expected_size: u64,
    expected_sha256: &str,
    bytes: &'a [u8],
    digest: F,
) -> bool {
    if !deliverable_length_agrees(expected_size, bytes.len() as u64) {
        return false;
    }
    deliverable_payload_agrees(expected_sha256, digest(bytes).as_str())
}

/// Rule — An opaque declaration accepts the native media type. An exact declaration must agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_media_agreement_result(declared, observed, result)))]
pub fn deliverable_media_agrees(declared: &str, observed: &str) -> bool {
    declared == OPAQUE || declared == observed
}
