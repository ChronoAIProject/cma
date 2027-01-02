//! Interpret the observed BSON shape before comparing a rollback cleanup receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_record_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupField<T> {
    Missing,
    WrongType,
    Document(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupFieldRefusal {
    Missing,
    WrongType,
}

// Rule — Only a document carries retained cleanup, with absent and wrong-type fields observed separately.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_document_result(field, result)))]
pub fn cleanup_document<T>(field: CleanupField<T>) -> Result<T, CleanupFieldRefusal> {
    match field {
        CleanupField::Missing => Err(CleanupFieldRefusal::Missing),
        CleanupField::WrongType => Err(CleanupFieldRefusal::WrongType),
        CleanupField::Document(document) => Ok(document),
    }
}
