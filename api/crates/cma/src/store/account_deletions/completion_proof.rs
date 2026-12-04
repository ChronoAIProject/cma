use sha2::{Digest as _, Sha256};

pub(in crate::store) const COMPLETION_SHA256: &str = "completion_sha256";

/// Bind the identity-free evidence to the receipt fields that committed it.
pub(in crate::store) fn completion_sha256(id: &str, at: &str, body: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"account-erasure-drain-completion-v1\0");
    digest.update(id.as_bytes());
    digest.update(b"\0");
    digest.update(at.as_bytes());
    digest.update(b"\0");
    digest.update(body.as_bytes());
    format!("{:x}", digest.finalize())
}
