use super::records::date;
use crate::deletion::{AccountDeletionError, ErasureEvent};
use mongodb::bson::Document;
pub fn event_document(
    event: &ErasureEvent,
    expiry: Option<&str>,
    schema_version: i64,
) -> Result<Document, AccountDeletionError> {
    let mut document = mongodb::bson::serialize_to_document(event)
        .map_err(|_| AccountDeletionError::Store("encode account deletion event".into()))?;
    document.insert("_id", format!("{}:{:020}", event.deletion_id, event.seq));
    document.insert("document_schema_version", schema_version);
    if let Some(expiry) = expiry {
        document.insert("expire_at", date(expiry)?);
    }
    Ok(document)
}
