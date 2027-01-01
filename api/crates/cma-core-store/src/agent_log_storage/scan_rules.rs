//! Which item of a raw cursor batch reaches stored-row validation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scan_rules_spec.rs");

/// Both refusals describe the wire batch. Neither says anything about the stored history.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BatchRefusal<E> {
    Undecodable(E),
    NotADocument,
}

/// Pass on exactly the borrowed document, and keep the driver's own error.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures legacy_scan_batch_row(item, row)))]
pub fn batch_row<T, E>(item: Result<Option<T>, E>) -> Result<T, BatchRefusal<E>> {
    match item {
        Ok(Some(document)) => Ok(document),
        Ok(None) => Err(BatchRefusal::NotADocument),
        Err(error) => Err(BatchRefusal::Undecodable(error)),
    }
}
