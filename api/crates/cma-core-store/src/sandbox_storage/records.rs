//! BSON model records use the Agent Manager's current schema version.
use super::record_rules::{stored_field, stored_number_matches, stored_text_matches, StoredField};
use crate::DOCUMENT_SCHEMA_VERSION;
pub use cma_kit_mongo::{record_bson, signed, unsigned};
use mongodb::bson::{Bson, Document};
use serde::de::DeserializeOwned;

// formal: blocked — Read the record at the schema version of this crate. | BSON and Serde decoders | No choice here. Decided by cma_kit_mongo::bson_values::read_record. | sandbox_records::a_record_is_read_only_at_the_current_version
pub fn read_record<T: DeserializeOwned>(document: &Document) -> Result<T, String> {
    cma_kit_mongo::read_record(document, DOCUMENT_SCHEMA_VERSION)
}

// formal: blocked — Require the schema version of this crate. | BSON Document | No choice here. Decided by cma_kit_mongo::bson_values::require_version. | sandbox_records::a_record_is_read_only_at_the_current_version
pub fn require_version(document: &Document) -> Result<(), String> {
    cma_kit_mongo::require_version(document, DOCUMENT_SCHEMA_VERSION)
}

// formal: core — Encode a present text unchanged and an absent one as BSON null. | sandbox_storage::record_rules::stored_field
pub fn nullable(value: Option<&String>) -> Bson {
    match stored_field(value) {
        StoredField::Value(text) => Bson::String(text.clone()),
        StoredField::Null => Bson::Null,
    }
}

// formal: core — Compare the stored text. A missing field and another BSON type never match. | sandbox_storage::record_rules::stored_text_matches
pub fn string_field_matches(document: &Document, field: &str, expected: &str) -> bool {
    stored_text_matches(document.get_str(field).ok(), expected)
}

// formal: core — Compare the stored 64-bit integer. A missing field and another BSON type never match. | sandbox_storage::record_rules::stored_number_matches
pub fn i64_field_matches(document: &Document, field: &str, expected: i64) -> bool {
    stored_number_matches(document.get_i64(field).ok(), expected)
}

#[cfg(test)]
mod tests;
