//! BSON model records use the Agent Manager's current schema version.
use crate::DOCUMENT_SCHEMA_VERSION;
pub use cma_kit_mongo::{record_bson, signed, unsigned};
use mongodb::bson::{Bson, Document};
use serde::de::DeserializeOwned;

pub mod rules;

// formal: core — Decode the current schema through the original Mongo Kit record reader. | BSON and Serde | Supply the fixed schema version and original document. | cma_kit_mongo::read_record
pub fn read_record<T: DeserializeOwned>(document: &Document) -> Result<T, String> {
    cma_kit_mongo::read_record(document, DOCUMENT_SCHEMA_VERSION)
}

// formal: core — Forward the original document and current schema to the Mongo Kit version reader. | BSON | Preserve the version refusal from the shared reader. | cma_kit_mongo::require_version
pub fn require_version(document: &Document) -> Result<(), String> {
    cma_kit_mongo::require_version(document, DOCUMENT_SCHEMA_VERSION)
}

// formal: no decision — Encode the optional borrowed string through its existing BSON representation.
pub fn nullable(value: Option<&String>) -> Bson {
    value.cloned().map(Bson::String).unwrap_or(Bson::Null)
}

// formal: core — Compare the original indexed string with its expected value. | BSON Document | Use the checked retained text comparison. | rules::retained_text
pub fn string_field_matches(document: &Document, field: &str, expected: &str) -> bool {
    crate::rules::retained_text(document.get_str(field).ok(), expected).is_ok()
}

// formal: core — Compare the original signed BSON long with its expected value. | BSON Document | Use the exact signed field check. | sandbox_storage::records::rules::signed_field
pub fn i64_field_matches(document: &Document, field: &str, expected: i64) -> bool {
    rules::signed_field(document.get_i64(field).ok(), expected)
}

#[cfg(test)]
mod tests;
