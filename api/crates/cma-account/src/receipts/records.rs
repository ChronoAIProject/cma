use crate::deletion::{subject_hash, AccountDeletion, AccountDeletionError};
use crate::erasure::{active_receipt_hash, receipt_identity_matches, receipt_millis};
use crate::store_policy::{
    plan_decoded_receipt, plan_receipt_header, project_replay_keys, receipt_envelope,
    DecodedReceipt, ReceiptHeader,
};
use cma_types::resource_access::digest_valid;
use mongodb::bson::{Bson, DateTime, Document};

// formal: no decision — Digest all bytes of the supplied request key.
pub fn key_hash(key: &str) -> String {
    cma_documents::document_artifacts::digest(key.as_bytes())
}
// formal: blocked — BSON Document supplies the stored hash and cma_types::resource_access::digest_valid checks its syntax. | active_index_refuses_mismatched_or_malformed_hashes
pub fn recover_subject_hash(document: &Document) -> Option<&str> {
    document
        .get_str("subject_hash")
        .ok()
        .filter(|hash| digest_valid(hash))
}
// formal: core — BSON supplies the two printed digests and the wrapper maps refusal to Store. | erasure::active_receipt_hash
pub fn active_hash(document: &Document) -> Result<&str, AccountDeletionError> {
    let invalid = || AccountDeletionError::Store("invalid active account hash identity".into());
    let subject = document.get_str("subject_hash").map_err(|_| invalid())?;
    let active = document
        .get_str("active_subject_hash")
        .map_err(|_| invalid())?;
    active_receipt_hash(subject, active, digest_valid(subject)).ok_or_else(invalid)
}
// formal: blocked — BSON Serde writes receipt fields, and the envelope from store_policy::receipt_envelope supplies the index, schema, request keys and expiry. | receipt_and_audit_rows_keep_the_existing_bson_keys
pub fn record_document(
    record: &AccountDeletion,
    keys: &[String],
    schema_version: i64,
) -> Result<Document, AccountDeletionError> {
    let mut document = mongodb::bson::serialize_to_document(record)
        .map_err(|_| AccountDeletionError::Store("encode account deletion".into()))?;
    let envelope = receipt_envelope(
        record.id.as_str(),
        schema_version,
        keys,
        record.expire_at.as_deref(),
    );
    document.remove("id");
    document.insert("_id", envelope.id);
    document.insert("document_schema_version", envelope.schema_version);
    document.insert("request_keys", envelope.request_keys.to_vec());
    if let Some(expiry) = envelope.expiry {
        document.insert("expire_at", date(expiry)?);
    }
    Ok(document)
}
// formal: blocked — BSON Serde decodes the body after store_policy::plan_receipt_header accepts the header. store_policy::plan_decoded_receipt binds both refusal branches to the decoded identity. | receipt_schema_and_replay_keys_refuse_in_order
pub fn read_record(
    mut document: Document,
    schema_version: i64,
) -> Result<AccountDeletion, AccountDeletionError> {
    let schema = document
        .remove("document_schema_version")
        .and_then(|version| version.as_i64());
    let id = match plan_receipt_header(schema, schema_version, document.remove("_id")) {
        ReceiptHeader::Decode(id) => id,
        ReceiptHeader::UnsupportedSchema => {
            return Err(AccountDeletionError::Store(
                "unsupported account deletion schema".into(),
            ));
        }
        ReceiptHeader::MissingIdentity => {
            return Err(AccountDeletionError::Store(
                "missing account deletion identity".into(),
            ));
        }
    };
    document.insert("id", id);
    document.remove("request_keys");
    if let Some(Bson::DateTime(expiry)) = document.get("expire_at") {
        let stamp = cma_types::rfc3339_at(expiry.to_system_time());
        document.insert("expire_at", stamp);
    }
    let decoded = mongodb::bson::deserialize_from_document::<AccountDeletion>(document)
        .ok()
        .map(|record| {
            let subject = record.subject.as_ref().map(subject_hash);
            let coherent = receipt_identity_matches(
                record.is_active(),
                cma_documents::document_artifacts::valid_id(record.id.as_str(), "acd_"),
                digest_valid(&record.subject_hash),
                &record.subject_hash,
                record.active_subject_hash.as_deref(),
                subject.as_deref(),
            );
            (record, coherent)
        });
    match plan_decoded_receipt(decoded) {
        DecodedReceipt::Read(record) => Ok(record),
        DecodedReceipt::Malformed => Err(AccountDeletionError::Store(
            "malformed account deletion".into(),
        )),
        DecodedReceipt::InconsistentIdentity => Err(AccountDeletionError::Store(
            "inconsistent account deletion identity".into(),
        )),
    }
}
// formal: core — Project BSON strings and refuse a malformed key at any index. | store_policy::project_replay_keys
pub fn request_keys(document: &Document) -> Result<Vec<String>, AccountDeletionError> {
    let observed: Vec<_> = document
        .get_array("request_keys")
        .map_err(|_| AccountDeletionError::Store("missing request replay identities".into()))?
        .iter()
        .map(Bson::as_str)
        .collect();
    project_replay_keys(&observed)
        .ok_or_else(|| AccountDeletionError::Store("invalid request replay identity".into()))
}
// formal: core — Convert a parsed timestamp to the BSON millisecond representation. | erasure::receipt_millis
pub fn date(stamp: &str) -> Result<DateTime, AccountDeletionError> {
    let seconds = cma_types::seconds_from_rfc3339(stamp).ok_or(AccountDeletionError::Invalid)?;
    let millis = receipt_millis(seconds).ok_or(AccountDeletionError::Invalid)?;
    Ok(DateTime::from_millis(millis))
}
