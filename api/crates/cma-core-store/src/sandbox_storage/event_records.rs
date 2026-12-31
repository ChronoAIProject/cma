//! BSON records for the Sandbox event stream.

use super::event_rules::sandbox_event_identity_matches;
use super::records::{read_record, record_bson, signed};
use crate::DOCUMENT_SCHEMA_VERSION;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::SandboxEvent;
use mongodb::bson::{doc, Document};

// formal: blocked — Format the Sandbox ID and zero-padded sequence as the existing Mongo key. | String formatting | No choice here. Both values are written as given. | sandbox_event_storage::sandbox_event_bson_requires_exact_identity_and_signed_sequence
pub fn event_id(id: &SandboxId, seq: u64) -> String {
    format!("{}:{seq:020}", id.as_str())
}

// formal: blocked — Encode the original Sandbox ID and a representable sequence beside the full event. | BSON and Serde encoders | Decided by cma_kit_mongo::integer::signed_value. | sandbox_event_storage::sandbox_event_bson_requires_exact_identity_and_signed_sequence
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

// formal: core — Require the stored identity and sequence to match the decoded event. | BSON Document | Pass the same three stored fields and their independently decoded values. | sandbox_storage::event_rules::sandbox_event_identity_matches
pub fn read_event(document: &Document) -> Result<SandboxEvent, SandboxStoreError> {
    let event: SandboxEvent = read_record(document).map_err(SandboxStoreError::Corrupt)?;
    let seq = signed(event.seq, "sandbox event sequence").map_err(SandboxStoreError::Corrupt)?;
    if !sandbox_event_identity_matches(
        (
            document.get_str("_id").ok(),
            document.get_str("sandbox_id").ok(),
            document.get_i64("seq").ok(),
        ),
        (
            &event_id(&event.sandbox_id, event.seq),
            event.sandbox_id.as_str(),
            seq,
        ),
    ) {
        return Err(SandboxStoreError::Corrupt(
            "sandbox event query fields disagree with its record".into(),
        ));
    }
    Ok(event)
}
