use crate::erasure::completion_digest_segments;
use sha2::{Digest as _, Sha256};

pub const COMPLETION_SHA256: &str = "completion_sha256";

/// Bind the identity-free evidence to the receipt fields that committed it.
// formal: core — Stream each proved framing segment into Sha256 and encode the digest. | erasure::completion_digest_segments
pub fn completion_sha256(id: &str, at: &str, body: &str) -> String {
    let mut digest = Sha256::new();
    for segment in completion_digest_segments(id, at, body) {
        digest.update(segment.as_bytes());
    }
    format!("{:x}", digest.finalize())
}
