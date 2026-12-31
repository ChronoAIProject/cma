//! Typed reads and codecs for stored Outbox debt fields.

use super::*;
use cma_sandbox_ops::outbox_claim_metadata::{
    self, stored_claim_metadata, ClaimMetadata, StoredAttemptsError, StoredClaim, StoredField,
};
use cma_sandbox_ops::outbox_finality_rules::debt_retry_floor;

pub(super) fn fenced_lease(row: &Document, expected_fence: i64) -> Result<&Document, WriterError> {
    let lease = match row.get("op_lease") {
        None | Some(Bson::Null) => return Err(WriterError::Superseded),
        Some(Bson::Document(lease)) => lease,
        _ => return Err(WriterError::Invalid("lifecycle fence")),
    };
    let current_fence = match lease.get("op_fence") {
        Some(Bson::Int32(value)) => i64::from(*value),
        Some(Bson::Int64(value)) => *value,
        _ => return Err(WriterError::Invalid("lifecycle fence")),
    };
    if current_fence < 0 {
        return Err(WriterError::Invalid("lifecycle fence"));
    }
    if current_fence != expected_fence {
        return Err(WriterError::StaleFence);
    }
    Ok(lease)
}

pub(super) fn verify_origin_lease(row: &Document, origin: &Origin) -> Result<(), WriterError> {
    let expected_fence = signed(origin.write_fence)?;
    let lease = fenced_lease(row, expected_fence)?;
    if row.get_str("owner").ok() != Some(origin.owner_id.as_str())
        || string(lease, "op_id")? != origin.op_id
    {
        return Err(WriterError::Superseded);
    }
    let admitted = if lease.contains_key("admitted_fence") {
        integer(lease, "admitted_fence")?
    } else {
        expected_fence
    };
    if admitted != signed(origin.op_fence)? {
        return Err(WriterError::DuplicateConflict);
    }
    Ok(())
}

pub(super) fn integer(row: &Document, field: &str) -> Result<i64, WriterError> {
    match row.get(field) {
        Some(Bson::Int32(value)) => Ok(i64::from(*value)),
        Some(Bson::Int64(value)) => Ok(*value),
        _ => Err(WriterError::Invalid("stored integer")),
    }
}

pub(super) fn optional_integer(row: &Document, field: &str) -> Result<Option<i64>, WriterError> {
    match row.get(field) {
        None => Ok(None),
        Some(Bson::Int32(value)) => Ok(Some(i64::from(*value))),
        Some(Bson::Int64(value)) => Ok(Some(*value)),
        _ => Err(WriterError::Invalid("stored integer")),
    }
}

// formal: no decision — Preserve the BSON decoder's missing, malformed or exact integer observation.
fn observed_integer(row: &Document, field: &str) -> StoredField<i64> {
    match optional_integer(row, field) {
        Ok(Some(value)) => StoredField::Value(value),
        Ok(None) => StoredField::Missing,
        Err(_) => StoredField::Invalid,
    }
}

// formal: core — Pass the original BSON shape and its three decoded claim fields to the qualifier. | cma_sandbox_ops::outbox_claim_metadata::stored_claim_metadata
pub(super) fn read_claim_metadata(row: &Document) -> ClaimMetadata {
    let claim = match row.get("claim") {
        None => StoredClaim::Missing,
        Some(Bson::Document(claim)) => StoredClaim::Document {
            member: claim.get_str("member").ok(),
            expires_at_ms: optional_integer(claim, "expires_at_ms")
                .ok()
                .flatten(),
            invalid_metadata: match claim.get("invalid_metadata") {
                None => StoredField::Missing,
                Some(Bson::Boolean(value)) => StoredField::Value(*value),
                _ => StoredField::Invalid,
            },
        },
        Some(_) => StoredClaim::Malformed,
    };
    stored_claim_metadata(observed_integer(row, "claim_revision"), claim)
}

// formal: core — Preserve the specified outbox error for each proved attempt-count refusal. | cma_sandbox_ops::outbox_claim_metadata::stored_attempts
pub(super) fn stored_attempts(row: &Document) -> Result<u64, WriterError> {
    outbox_claim_metadata::stored_attempts(observed_integer(row, "attempts")).map_err(|error| {
        match error {
            StoredAttemptsError::IntegerRequired => WriterError::Invalid("stored integer"),
            StoredAttemptsError::Negative => WriterError::Invalid("stored attempts"),
        }
    })
}

pub(super) fn string<'a>(row: &'a Document, field: &str) -> Result<&'a str, WriterError> {
    let value = row
        .get_str(field)
        .map_err(|_| WriterError::Invalid("stored string"))?;
    nonempty(value)?;
    Ok(value)
}

pub(super) fn status(row: &Document) -> Result<OutboxStatus, WriterError> {
    match string(row, "status")? {
        "guard_pending" => Ok(GUARD),
        "pending" => Ok(PENDING),
        "settled" => Ok(SETTLED),
        "dead_letter" => Ok(OutboxStatus::DeadLetter),
        _ => Err(WriterError::Invalid("stored status")),
    }
}

pub(super) fn encode<T: Serialize>(value: &T) -> Result<Document, WriterError> {
    mongodb::bson::serialize_to_document(value).map_err(|_| WriterError::Invalid("outbox BSON"))
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(value: &Document) -> Result<T, WriterError> {
    mongodb::bson::deserialize_from_document(value.clone())
        .map_err(|_| WriterError::Invalid("stored outbox payload"))
}

pub(super) fn same_identity(row: &Document, envelope: &Document) -> bool {
    envelope
        .iter()
        .all(|(field, value)| row.get(field) == Some(value))
}

pub(super) fn optional_document<'a>(
    row: &'a Document,
    field: &str,
) -> Result<Option<&'a Document>, WriterError> {
    row.get(field)
        .map(|value| {
            value
                .as_document()
                .ok_or(WriterError::Invalid("stored document"))
        })
        .transpose()
}

impl AttemptResult {
    /// Ensure retry/deferral due times remain strictly after the commit clock.
    pub(crate) fn clamp_retry_due(self, min_due_ms: i64) -> Self {
        match self {
            Self::Retry {
                next_attempt_at_ms,
                error,
            } => Self::Retry {
                next_attempt_at_ms: debt_retry_floor(next_attempt_at_ms, min_due_ms),
                error,
            },
            Self::DeferMintQuiescence {
                next_attempt_at_ms,
                anchor_ms,
            } => Self::DeferMintQuiescence {
                next_attempt_at_ms: debt_retry_floor(next_attempt_at_ms, min_due_ms),
                anchor_ms,
            },
            other => other,
        }
    }
}
