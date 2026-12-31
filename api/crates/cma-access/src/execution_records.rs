//! Retained BSON envelopes for resource execution records.

use bson::{doc, Document};
use serde::{de::DeserializeOwned, Serialize};

use crate::{
    revocations::{ExecutionError, ExecutionResult},
    rules::{
        execution_envelope_tag, execution_record_size, ExecutionRecordMode,
        EXECUTION_RECORD_PROTOCOL,
    },
};

/// Encode a retained execution payload with its schema tag.
// formal: blocked — Encode the supplied payload and envelope. | Serde JSON and BSON | Serde encodes the exact payload bytes and bson::doc! writes the fixed envelope. execution_record_size proves the Capacity refusal. | execution_records::retained_envelopes_preserve_wire_values_and_bounds
pub fn encode<T: Serialize>(id: &str, record: &T) -> ExecutionResult<Document> {
    let value = serde_json::to_string(record).map_err(|_| ExecutionError::Corrupt)?;
    execution_record_size(ExecutionRecordMode::Write, value.len())?;
    Ok(doc! {"_id":id,"protocol":EXECUTION_RECORD_PROTOCOL,"record":value})
}

/// Read the supported envelope before decoding its bounded JSON payload.
// formal: blocked — Read the versioned execution payload. | BSON and Serde JSON | BSON decodes the integer and string types, and Serde decodes the retained JSON. execution_envelope_tag and execution_record_size prove the exact tag and length refusals. | execution_records::retained_envelopes_preserve_wire_values_and_bounds
pub fn decode<T: DeserializeOwned>(document: &Document) -> ExecutionResult<T> {
    execution_envelope_tag(document.get_i32("protocol").ok())?;
    let text = document
        .get_str("record")
        .map_err(|_| ExecutionError::Corrupt)?;
    execution_record_size(ExecutionRecordMode::Read, text.len())?;
    serde_json::from_str(text).map_err(|_| ExecutionError::Corrupt)
}

/// Project the replacement payload as a field update.
// formal: no decision — Remove the row identity and wrap the remaining supplied fields in the fixed BSON setter.
pub fn update_record(mut next: Document) -> Document {
    // The protocol writer owns the payload fields. Erasure attribution belongs
    // to the original admission and must survive subsequent state transitions.
    next.remove("_id");
    doc! {"$set":next}
}
