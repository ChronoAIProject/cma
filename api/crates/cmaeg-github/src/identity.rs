use std::fmt::Write as _;

use serde::Serialize;
use sha2::{Digest, Sha256};

pub fn body_sha256(body: &[u8]) -> String {
    let digest = Sha256::digest(body);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

pub fn record_identity(kind: &str, value: &impl Serialize) -> String {
    let bytes = serde_json::to_vec(&("github.com", kind, value)).expect("serializable identity");
    format!("{kind}_{}", body_sha256(&bytes))
}

pub fn duplicate_matches(
    existing_event: &str,
    existing_fingerprint: &str,
    event: &str,
    fingerprint: &str,
) -> bool {
    existing_event == event && existing_fingerprint == fingerprint
}
