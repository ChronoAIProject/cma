//! Bind the retained root fingerprint to the original serialized bytes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("model_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires serialized matches Some(bytes) ==> digest.requires((bytes,)),
    ensures archive_root_digest_rule(serialized, digest, result)
))]
pub fn digest_encoded_roots<T, D>(serialized: Option<T>, digest: impl FnOnce(T) -> D) -> Option<D> {
    match serialized {
        Some(bytes) => Some(digest(bytes)),
        None => None,
    }
}
