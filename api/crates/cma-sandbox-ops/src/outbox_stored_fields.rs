//! Typed reads and codecs for stored outbox debt fields.

use cma_types::OutboxStatus;
use mongodb::bson::{self, Bson, Document};
use serde::Serialize;

use crate::{
    outbox_claim_metadata::{
        self, outbox_identity_text_valid, stored_claim_metadata, ClaimMetadata,
        StoredAttemptsError, StoredClaim, StoredField,
    },
    outbox_stored_fields_rules::{
        admitted_fence_matches, qualify_fence, stored_identity_subset, stored_lease_document,
        stored_numeric_field, stored_origin_field, stored_outbox_status, stored_signed_fence,
        FenceRefusal, LeaseDocument, LeaseDocumentRefusal, StoredNumeric,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredFieldError {
    Superseded,
    StaleFence,
    DuplicateConflict,
    Invalid(&'static str),
}

pub struct StoredLeaseOrigin<'a> {
    pub owner: &'a str,
    pub operation: &'a str,
    pub admitted_fence: u64,
    pub write_fence: u64,
}

// formal: blocked — Read the original BSON lease and fence, and apply stored_lease_document and qualify_fence. | outbox_stored_fields::stored_fields_preserve_lease_refusal_order
fn fenced_lease(row: &Document, expected_fence: i64) -> Result<&Document, StoredFieldError> {
    let observed = match row.get("op_lease") {
        None | Some(Bson::Null) => LeaseDocument::Absent,
        Some(Bson::Document(lease)) => LeaseDocument::Document(lease),
        _ => LeaseDocument::Malformed,
    };
    let lease = stored_lease_document(observed).map_err(|error| match error {
        LeaseDocumentRefusal::Superseded => StoredFieldError::Superseded,
        LeaseDocumentRefusal::Invalid => StoredFieldError::Invalid("lifecycle fence"),
    })?;
    let current = optional_integer(lease, "op_fence").ok().flatten();
    qualify_fence(current, expected_fence).map_err(|error| match error {
        FenceRefusal::Invalid => StoredFieldError::Invalid("lifecycle fence"),
        FenceRefusal::Stale => StoredFieldError::StaleFence,
    })?;
    Ok(lease)
}

// formal: blocked — Decode BSON lease fields in order. Calls stored_signed_fence, stored_origin_field and admitted_fence_matches. | outbox_stored_fields::stored_fields_preserve_lease_refusal_order
pub fn verify_origin_lease(
    row: &Document,
    origin: StoredLeaseOrigin<'_>,
) -> Result<(), StoredFieldError> {
    let expected_fence = stored_signed_fence(origin.write_fence)
        .ok_or(StoredFieldError::Invalid("BSON integer range"))?;
    let lease = fenced_lease(row, expected_fence)?;
    if !stored_origin_field(row.get_str("owner").ok(), origin.owner) {
        return Err(StoredFieldError::Superseded);
    }
    if !stored_origin_field(Some(string(lease, "op_id")?), origin.operation) {
        return Err(StoredFieldError::Superseded);
    }
    let admitted = optional_integer(lease, "admitted_fence")?;
    let expected_admitted = stored_signed_fence(origin.admitted_fence)
        .ok_or(StoredFieldError::Invalid("BSON integer range"))?;
    if !admitted_fence_matches(admitted, expected_fence, expected_admitted) {
        return Err(StoredFieldError::DuplicateConflict);
    }
    Ok(())
}

// formal: blocked — Read the exact BSON integer projection and require a value. | outbox_stored_fields::stored_fields_decode_exact_bson_and_status
pub fn integer(row: &Document, field: &str) -> Result<i64, StoredFieldError> {
    optional_integer(row, field)?.ok_or(StoredFieldError::Invalid("stored integer"))
}

// formal: blocked — Project the original BSON integer shape for stored_numeric_field. | outbox_stored_fields::stored_fields_decode_exact_bson_and_status
pub fn optional_integer(row: &Document, field: &str) -> Result<Option<i64>, StoredFieldError> {
    let observed = match row.get(field) {
        None => StoredNumeric::Missing,
        Some(Bson::Int32(value)) => StoredNumeric::Int32(*value),
        Some(Bson::Int64(value)) => StoredNumeric::Int64(*value),
        _ => StoredNumeric::Invalid,
    };
    stored_numeric_field(observed).ok_or(StoredFieldError::Invalid("stored integer"))
}

// formal: blocked — Project the BSON decoder's missing, malformed or exact integer observation. | outbox_stored_fields::stored_fields_decode_exact_bson_and_status
fn observed_integer(row: &Document, field: &str) -> StoredField<i64> {
    match optional_integer(row, field) {
        Ok(Some(value)) => StoredField::Value(value),
        Ok(None) => StoredField::Missing,
        Err(_) => StoredField::Invalid,
    }
}

// formal: blocked — Project the original claim and revision fields for stored_claim_metadata. | outbox_stored_fields::stored_fields_keep_claim_and_attempt_evidence
pub fn read_claim_metadata(row: &Document) -> ClaimMetadata {
    let claim = match row.get("claim") {
        None => StoredClaim::Missing,
        Some(Bson::Document(claim)) => StoredClaim::Document {
            member: claim.get_str("member").ok(),
            expires_at_ms: optional_integer(claim, "expires_at_ms").ok().flatten(),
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

// formal: core — Map exact counter qualification to the original stored errors. | outbox_claim_metadata::stored_attempts
pub fn stored_attempts(row: &Document) -> Result<u64, StoredFieldError> {
    outbox_claim_metadata::stored_attempts(observed_integer(row, "attempts")).map_err(|error| {
        match error {
            StoredAttemptsError::IntegerRequired => StoredFieldError::Invalid("stored integer"),
            StoredAttemptsError::Negative => StoredFieldError::Invalid("stored attempts"),
        }
    })
}

// formal: blocked — Decode the original BSON string for outbox_identity_text_valid. | outbox_stored_fields::stored_fields_decode_exact_bson_and_status
pub fn string<'a>(row: &'a Document, field: &str) -> Result<&'a str, StoredFieldError> {
    let value = row
        .get_str(field)
        .map_err(|_| StoredFieldError::Invalid("stored string"))?;
    if !outbox_identity_text_valid(value) {
        return Err(StoredFieldError::Invalid("empty or malformed identity"));
    }
    Ok(value)
}

// formal: core — Read the original BSON text before classifying it. | outbox_stored_fields_rules::stored_outbox_status
pub fn status(row: &Document) -> Result<OutboxStatus, StoredFieldError> {
    stored_outbox_status(string(row, "status")?).ok_or(StoredFieldError::Invalid("stored status"))
}

// formal: blocked — Use the BSON library to encode the exact supplied value as a document. | outbox_stored_fields::stored_fields_decode_exact_bson_and_status
pub fn encode<T: Serialize>(value: &T) -> Result<Document, StoredFieldError> {
    bson::serialize_to_document(value).map_err(|_| StoredFieldError::Invalid("outbox BSON"))
}

// formal: blocked — Use the BSON library to decode the same document to the supplied type. | outbox_stored_fields::stored_fields_decode_exact_bson_and_status
pub fn decode<T: serde::de::DeserializeOwned>(value: &Document) -> Result<T, StoredFieldError> {
    bson::deserialize_from_document(value.clone())
        .map_err(|_| StoredFieldError::Invalid("stored outbox payload"))
}

// formal: blocked — Observe each original immutable field through native BSON equality for stored_identity_subset. | outbox_stored_fields::stored_fields_match_the_original_subset
pub fn same_identity(row: &Document, envelope: &Document) -> bool {
    let fields = envelope
        .iter()
        .map(|(field, value)| row.get(field).map(|observed| observed == value))
        .collect::<Vec<_>>();
    stored_identity_subset(&fields)
}

// formal: blocked — Use the BSON library to read the exact optional document without ignoring invalid types. | outbox_stored_fields::stored_fields_decode_exact_bson_and_status
pub fn optional_document<'a>(
    row: &'a Document,
    field: &str,
) -> Result<Option<&'a Document>, StoredFieldError> {
    row.get(field)
        .map(|value| {
            value
                .as_document()
                .ok_or(StoredFieldError::Invalid("stored document"))
        })
        .transpose()
}
