//! BSON records for the Sandbox event stream.

use super::records::{i64_field_matches, read_record, record_bson, signed, string_field_matches};
use crate::DOCUMENT_SCHEMA_VERSION;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::SandboxEvent;
use mongodb::bson::{doc, Document};

// formal: no decision — Format the Sandbox ID and zero-padded sequence as the existing Mongo key.
pub fn event_id(id: &SandboxId, seq: u64) -> String {
    format!("{}:{seq:020}", id.as_str())
}

// formal: open — Encode the original Sandbox ID and a representable sequence beside the full event. | event_index_and_gap_detector_are_exact
pub fn event_document(event: &SandboxEvent) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": event_id(&event.sandbox_id, event.seq),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "sandbox_id": event.sandbox_id.as_str(),
        "seq": signed(event.seq, "sandbox event sequence")
            .map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(event).map_err(SandboxStoreError::Corrupt)?,
    })
}

// formal: open — Require the stored identity and sequence to match the decoded event. | event_index_and_gap_detector_are_exact
pub fn read_event(document: &Document) -> Result<SandboxEvent, SandboxStoreError> {
    let event: SandboxEvent = read_record(document).map_err(SandboxStoreError::Corrupt)?;
    let seq = signed(event.seq, "sandbox event sequence").map_err(SandboxStoreError::Corrupt)?;
    if !string_field_matches(document, "_id", &event_id(&event.sandbox_id, event.seq))
        || !string_field_matches(document, "sandbox_id", event.sandbox_id.as_str())
        || !i64_field_matches(document, "seq", seq)
    {
        return Err(SandboxStoreError::Corrupt(
            "sandbox event query fields disagree with its record".into(),
        ));
    }
    Ok(event)
}
