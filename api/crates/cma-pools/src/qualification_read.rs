//! Retrieve the original target document bytes for qualification.

use std::future::Future;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("qualification_read_spec.rs");

/// Read the target exactly once and let the adapter transfer its original bytes.
// formal: core — Read the checked target key and preserve missing, present and failed outcomes. | qualification_read::qualified_target_id
pub fn target_document_bytes<'a, D, E, Read, Pending, IntoBytes>(
    pool_id: &'a str,
    read: Read,
    into_bytes: IntoBytes,
) -> impl Future<Output = Result<Option<Vec<u8>>, E>> + use<'a, D, E, Read, Pending, IntoBytes>
where
    Read: FnOnce(&'a str) -> Pending,
    Pending: Future<Output = Result<Option<D>, E>>,
    IntoBytes: FnOnce(D) -> Vec<u8>,
{
    let pool_id = qualified_target_id(pool_id);
    async move {
        let raw = read(pool_id).await?;
        Ok(raw.map(into_bytes))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures qualified_target_id_rule(pool_id, result)))]
pub fn qualified_target_id(pool_id: &str) -> &str {
    pool_id
}
