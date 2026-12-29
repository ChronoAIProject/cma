use crate::byte_sink::digest_hex;
use sha2::{Digest as _, Sha256};

mod framing;

#[cfg(verus_keep_ghost)]
include!("acp_inbound_exports_spec.rs");

// formal: blocked — Hash the framed permission locator and render the library result. | sha2 | Sha256 owns the hash state and final digest. The encoder and lowercase renderer are checked separately. | prompt_identity::retained_request_identity_digests_match_literal_fixtures
pub fn permission_id(locator: &crate::PermissionLocator) -> String {
    let mut digest = Sha256::new();
    framing::encode_permission_locator(&mut digest, locator.as_str());
    digest_hex(&digest.finalize().into())
}
