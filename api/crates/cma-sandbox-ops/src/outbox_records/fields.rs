//! Translate Sandbox Ops stored field results at the existing outbox API.

use super::*;
use crate::outbox_stored_fields::{self as stored, StoredFieldError, StoredLeaseOrigin};

// formal: no decision — Preserve the original writer error for each field refusal.
pub fn writer_error(error: StoredFieldError) -> WriterError {
    match error {
        StoredFieldError::Superseded => WriterError::Superseded,
        StoredFieldError::StaleFence => WriterError::StaleFence,
        StoredFieldError::DuplicateConflict => WriterError::DuplicateConflict,
        StoredFieldError::Invalid(detail) => WriterError::Invalid(detail),
    }
}

// formal: no decision — Forward the actual owner, operation and two fences to Sandbox Ops.
pub fn verify_origin_lease(row: &Document, origin: &Origin) -> Result<(), WriterError> {
    stored::verify_origin_lease(
        row,
        StoredLeaseOrigin {
            owner: origin.owner_id.as_str(),
            operation: &origin.op_id,
            admitted_fence: origin.op_fence,
            write_fence: origin.write_fence,
        },
    )
    .map_err(writer_error)
}

// formal: no decision — Forward the original stored integer read.
pub fn integer(row: &Document, field: &str) -> Result<i64, WriterError> {
    stored::integer(row, field).map_err(writer_error)
}

// formal: no decision — Forward the original optional stored integer read.
pub fn optional_integer(row: &Document, field: &str) -> Result<Option<i64>, WriterError> {
    stored::optional_integer(row, field).map_err(writer_error)
}

pub use stored::{read_claim_metadata, same_identity};

// formal: no decision — Forward the original attempt counter.
pub fn stored_attempts(row: &Document) -> Result<u64, WriterError> {
    stored::stored_attempts(row).map_err(writer_error)
}

// formal: no decision — Forward the original stored string read.
pub fn string<'a>(row: &'a Document, field: &str) -> Result<&'a str, WriterError> {
    stored::string(row, field).map_err(writer_error)
}

// formal: no decision — Forward the original stored status read.
pub fn status(row: &Document) -> Result<OutboxStatus, WriterError> {
    stored::status(row).map_err(writer_error)
}

// formal: no decision — Forward the original BSON encoding.
pub fn encode<T: Serialize>(value: &T) -> Result<Document, WriterError> {
    stored::encode(value).map_err(writer_error)
}

// formal: no decision — Forward the original BSON decoding.
pub fn decode<T: serde::de::DeserializeOwned>(value: &Document) -> Result<T, WriterError> {
    stored::decode(value).map_err(writer_error)
}

// formal: no decision — Forward the original optional BSON document read.
pub fn optional_document<'a>(
    row: &'a Document,
    field: &str,
) -> Result<Option<&'a Document>, WriterError> {
    stored::optional_document(row, field).map_err(writer_error)
}
