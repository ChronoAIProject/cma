//! Original Sandbox binding identity and request digest checks.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_binding_spec.rs");

#[derive(Clone)]
pub struct BoundRuntime<Store> {
    pub sandbox_id: String,
    pub request_sha256: Option<String>,
    pub store: Store,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures binding_identity_matches_rule(current, requested, matches)))]
pub fn binding_identity_matches(current: &str, requested: &str) -> bool {
    current == requested
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures native_binding_digest_rule(digest@, allowed)))]
pub fn native_binding_digest_allowed(digest: &[u8]) -> bool {
    if digest.len() != 64 { return false; }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant digest.len() == 64, forall |i: int| 0 <= i < index ==> binding_hex_byte(#[trigger] digest@[i])))]
    for index in 0..digest.len() {
        let byte = digest[index];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte) || (b'A'..=b'F').contains(&byte)) {
            return false;
        }
    }
    true
}
