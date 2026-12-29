use crate::deletion::{subject_hash, AccountDeletion, AccountDeletionError};
use crate::erasure::{active_receipt_hash, receipt_identity_matches, receipt_millis};
use mongodb::bson::{Bson, DateTime, Document};

pub fn key_hash(key: &str) -> String {
    cma_documents::document_artifacts::digest(key.as_bytes())
}
// formal: core — Apply the shared lowercase hexadecimal rule to a 64-byte digest. | cma_documents::rules::lower_hex
fn valid_subject_hash(hash: &str) -> bool {
    cma_documents::rules::lower_hex(hash.as_bytes(), 64)
}
pub fn recover_subject_hash(document: &Document) -> Option<&str> {
    document
        .get_str("subject_hash")
        .ok()
        .filter(|hash| valid_subject_hash(hash))
}
// formal: core — BSON supplies the two printed digests and the wrapper maps refusal to Store. | erasure::active_receipt_hash
pub fn active_hash(document: &Document) -> Result<&str, AccountDeletionError> {
    let invalid = || AccountDeletionError::Store("invalid active account hash identity".into());
    let subject = document.get_str("subject_hash").map_err(|_| invalid())?;
    let active = document
        .get_str("active_subject_hash")
        .map_err(|_| invalid())?;
    active_receipt_hash(subject, active, valid_subject_hash(subject)).ok_or_else(invalid)
}
pub fn record_document(
    record: &AccountDeletion,
    keys: &[String],
    schema_version: i64,
) -> Result<Document, AccountDeletionError> {
    let mut document = mongodb::bson::serialize_to_document(record)
        .map_err(|_| AccountDeletionError::Store("encode account deletion".into()))?;
    document.remove("id");
    document.insert("_id", record.id.as_str());
    document.insert("document_schema_version", schema_version);
    document.insert("request_keys", keys.to_vec());
    if let Some(expiry) = &record.expire_at {
        document.insert("expire_at", date(expiry)?);
    }
    Ok(document)
}
pub fn read_record(
    mut document: Document,
    schema_version: i64,
) -> Result<AccountDeletion, AccountDeletionError> {
    if document
        .remove("document_schema_version")
        .and_then(|version| version.as_i64())
        != Some(schema_version)
    {
        return Err(AccountDeletionError::Store(
            "unsupported account deletion schema".into(),
        ));
    }
    let id = document
        .remove("_id")
        .ok_or_else(|| AccountDeletionError::Store("missing account deletion identity".into()))?;
    document.insert("id", id);
    document.remove("request_keys");
    if let Some(Bson::DateTime(expiry)) = document.get("expire_at") {
        let stamp = cma_types::rfc3339_at(expiry.to_system_time());
        document.insert("expire_at", stamp);
    }
    let record: AccountDeletion = mongodb::bson::deserialize_from_document(document)
        .map_err(|_| AccountDeletionError::Store("malformed account deletion".into()))?;
    let subject = record.subject.as_ref().map(subject_hash);
    if !receipt_identity_matches(
        record.is_active(),
        cma_documents::document_artifacts::valid_id(record.id.as_str(), "acd_"),
        valid_subject_hash(&record.subject_hash),
        &record.subject_hash,
        record.active_subject_hash.as_deref(),
        subject.as_deref(),
    ) {
        return Err(AccountDeletionError::Store(
            "inconsistent account deletion identity".into(),
        ));
    }
    Ok(record)
}
pub fn request_keys(document: &Document) -> Result<Vec<String>, AccountDeletionError> {
    document
        .get_array("request_keys")
        .map_err(|_| AccountDeletionError::Store("missing request replay identities".into()))?
        .iter()
        .map(|value| {
            value.as_str().map(str::to_owned).ok_or_else(|| {
                AccountDeletionError::Store("invalid request replay identity".into())
            })
        })
        .collect()
}
// formal: core — Convert a parsed timestamp to the BSON millisecond representation. | erasure::receipt_millis
pub fn date(stamp: &str) -> Result<DateTime, AccountDeletionError> {
    let millis = cma_types::seconds_from_rfc3339(stamp)
        .and_then(receipt_millis)
        .ok_or(AccountDeletionError::Invalid)?;
    Ok(DateTime::from_millis(millis))
}
