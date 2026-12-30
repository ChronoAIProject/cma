use super::{
    activation_id, delete_generation, digest_bytes, document_path, inventory_binding,
    maintenance_admission, upload_digest_suffix, valid_generation, valid_source, DocumentError,
};
use crate::document_artifacts::MAX_BLOB_CURSOR_BYTES;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("adapter_admission_spec.rs");

/// Rule — Only an absent inventory can be unbound. A present field must decode and match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_inventory_binding_result(present, decoded, requested, result)))]
pub fn stored_inventory_binding(
    present: bool,
    decoded: Option<&str>,
    requested: &str,
) -> Result<(), DocumentError> {
    if present && decoded.is_none() {
        return Err(DocumentError::Corrupt);
    }
    inventory_binding(Ok(decoded), requested)
}

/// Rule — A binding request names a canonical activation and two independently valid digests.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_binding_request_result(activation@, inventory@, namespace@, result)))]
pub fn storage_binding_request(
    activation: &[u8],
    inventory: &[u8],
    namespace: &[u8],
) -> Result<(), DocumentError> {
    if activation_id(activation) && digest_bytes(inventory) && digest_bytes(namespace) {
        Ok(())
    } else {
        Err(DocumentError::Invalid)
    }
}

/// Rule — Check actual upload size and generation before hashing. Once the digest is supplied, the path must end with that exact digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_upload_admission_result(bytes, generation, path_and_digest, result)))]
pub fn storage_upload_admission(
    bytes: usize,
    generation: u64,
    path_and_digest: Option<(&[u8], &[u8])>,
) -> Result<(), DocumentError> {
    if !valid_source(bytes, false) || !valid_generation(generation) {
        return Err(DocumentError::Invalid);
    }
    if let Some((path, digest)) = path_and_digest {
        if !upload_digest_suffix(path, digest) {
            return Err(DocumentError::Invalid);
        }
    }
    Ok(())
}

/// Rule — Enabled listing requires a document prefix and an optional cursor within 4,096 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_listing_request_result(enabled, prefix@, cursor_bytes, result)))]
pub fn maintenance_listing_request(
    enabled: bool,
    prefix: &[u8],
    cursor_bytes: Option<usize>,
) -> Result<(), DocumentError> {
    maintenance_admission(
        enabled,
        document_path(prefix, true) && cursor_bytes.unwrap_or(0) <= MAX_BLOB_CURSOR_BYTES,
    )
}

/// Rule — Enabled fenced deletion requires an exact document object key and a successor generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fenced_delete_request_result(enabled, key@, generation, result)))]
pub fn fenced_delete_request(
    enabled: bool,
    key: &[u8],
    generation: u64,
) -> Result<(), DocumentError> {
    maintenance_admission(
        enabled,
        document_path(key, false) && delete_generation(generation),
    )
}
