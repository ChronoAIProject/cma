//! Agreement between an answer's retained reference and a fresh read.

use cma_documents::media::OPAQUE;

/// Metadata fields that must agree with the retained answer reference.
#[derive(Clone, Copy, Debug)]
pub(super) struct DeliverableIdentity<'a> {
    pub name: &'a str,
    pub media_type: &'a str,
    pub size_bytes: u64,
    pub sha256: &'a str,
}

/// Rule — Every metadata field must agree with the retained reference.
pub(super) fn deliverable_metadata_agrees(
    expected: DeliverableIdentity<'_>,
    observed: DeliverableIdentity<'_>,
) -> bool {
    expected.name == observed.name
        && expected.media_type == observed.media_type
        && expected.size_bytes == observed.size_bytes
        && expected.sha256 == observed.sha256
}

/// Rule — Hashing is necessary only when the received byte count matches.
pub(super) fn deliverable_length_agrees(expected_size: u64, observed_size: u64) -> bool {
    expected_size == observed_size
}

/// Rule — The computed digest must equal the retained digest.
pub(super) fn deliverable_payload_agrees(expected_sha256: &str, observed_sha256: &str) -> bool {
    expected_sha256 == observed_sha256
}

/// Rule — An opaque declaration accepts the native media type. An exact declaration must agree.
pub(super) fn deliverable_media_agrees(declared: &str, observed: &str) -> bool {
    declared == OPAQUE || declared == observed
}
