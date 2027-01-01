//! Translate Sandbox Ops stored field results at the existing outbox API.

use super::*;
use cma_sandbox_ops::{
    outbox_stored_fields::{self as stored, StoredFieldError, StoredLeaseOrigin},
    outbox_stored_fields_rules::{stored_due_floor, StoredDue},
};

// formal: no decision — Preserve the original writer error for each field refusal.
pub(super) fn writer_error(error: StoredFieldError) -> WriterError {
    match error {
        StoredFieldError::Superseded => WriterError::Superseded,
        StoredFieldError::StaleFence => WriterError::StaleFence,
        StoredFieldError::DuplicateConflict => WriterError::DuplicateConflict,
        StoredFieldError::Invalid(detail) => WriterError::Invalid(detail),
    }
}

// formal: no decision — Forward the actual owner, operation and two fences to Sandbox Ops.
pub(super) fn verify_origin_lease(row: &Document, origin: &Origin) -> Result<(), WriterError> {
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
pub(super) fn integer(row: &Document, field: &str) -> Result<i64, WriterError> {
    stored::integer(row, field).map_err(writer_error)
}

// formal: no decision — Forward the original optional stored integer read.
pub(super) fn optional_integer(row: &Document, field: &str) -> Result<Option<i64>, WriterError> {
    stored::optional_integer(row, field).map_err(writer_error)
}

pub(super) use stored::{read_claim_metadata, same_identity};

// formal: no decision — Forward the original attempt counter.
pub(super) fn stored_attempts(row: &Document) -> Result<u64, WriterError> {
    stored::stored_attempts(row).map_err(writer_error)
}

// formal: no decision — Forward the original stored string read.
pub(super) fn string<'a>(row: &'a Document, field: &str) -> Result<&'a str, WriterError> {
    stored::string(row, field).map_err(writer_error)
}

// formal: no decision — Forward the original stored status read.
pub(super) fn status(row: &Document) -> Result<OutboxStatus, WriterError> {
    stored::status(row).map_err(writer_error)
}

// formal: no decision — Forward the original BSON encoding.
pub(super) fn encode<T: Serialize>(value: &T) -> Result<Document, WriterError> {
    stored::encode(value).map_err(writer_error)
}

// formal: no decision — Forward the original BSON decoding.
pub(super) fn decode<T: serde::de::DeserializeOwned>(value: &Document) -> Result<T, WriterError> {
    stored::decode(value).map_err(writer_error)
}

// formal: no decision — Forward the original optional BSON document read.
pub(super) fn optional_document<'a>(
    row: &'a Document,
    field: &str,
) -> Result<Option<&'a Document>, WriterError> {
    stored::optional_document(row, field).map_err(writer_error)
}

impl AttemptResult {
    // formal: no decision — Project the original attempt variant and return exactly the selected due time and payload.
    pub(crate) fn clamp_retry_due(self, min_due_ms: i64) -> Self {
        let attempt = match self {
            Self::Retry {
                next_attempt_at_ms,
                error,
            } => StoredDue::Retry(next_attempt_at_ms, error),
            Self::DeferMintQuiescence {
                next_attempt_at_ms,
                anchor_ms,
            } => StoredDue::Defer(next_attempt_at_ms, anchor_ms),
            other => StoredDue::Unchanged(other),
        };
        match stored_due_floor(attempt, min_due_ms) {
            StoredDue::Retry(next_attempt_at_ms, error) => Self::Retry {
                next_attempt_at_ms,
                error,
            },
            StoredDue::Defer(next_attempt_at_ms, anchor_ms) => Self::DeferMintQuiescence {
                next_attempt_at_ms,
                anchor_ms,
            },
            StoredDue::Unchanged(other) => other,
        }
    }
}
