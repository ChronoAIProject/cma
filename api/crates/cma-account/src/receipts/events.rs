use super::records::date;
use crate::deletion::{AccountDeletionError, ErasureEvent};
use crate::event_policy::event_envelope;
use mongodb::bson::Document;
// formal: blocked — BSON Serde, UTF-8 conversion and BSON DateTime encode the fields selected by event_policy::event_envelope. | event_receipt_uses_exact_key_schema_and_expiry
pub fn event_document(
    event: &ErasureEvent,
    expiry: Option<&str>,
    schema_version: i64,
) -> Result<Document, AccountDeletionError> {
    let mut document = mongodb::bson::serialize_to_document(event)
        .map_err(|_| AccountDeletionError::Store("encode account deletion event".into()))?;
    let envelope = event_envelope(
        event.deletion_id.as_str(),
        event.seq,
        schema_version,
        expiry,
    );
    let sequence = std::str::from_utf8(&envelope.sequence)
        .map_err(|_| AccountDeletionError::Store("encode account deletion event".into()))?;
    let key = [envelope.deletion_id, envelope.separator, sequence].concat();
    document.insert("_id", key);
    document.insert("document_schema_version", envelope.schema_version);
    if let Some(expiry) = envelope.expiry {
        document.insert("expire_at", date(expiry)?);
    }
    Ok(document)
}
