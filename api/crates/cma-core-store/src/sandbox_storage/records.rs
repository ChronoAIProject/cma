//! BSON model records use the Agent Manager's current schema version.
use crate::DOCUMENT_SCHEMA_VERSION;
pub use cma_kit_mongo::{record_bson, signed, unsigned};
use mongodb::bson::{Bson, Document};
use serde::de::DeserializeOwned;

pub fn read_record<T: DeserializeOwned>(document: &Document) -> Result<T, String> {
    cma_kit_mongo::read_record(document, DOCUMENT_SCHEMA_VERSION)
}

pub fn require_version(document: &Document) -> Result<(), String> {
    cma_kit_mongo::require_version(document, DOCUMENT_SCHEMA_VERSION)
}

pub fn nullable(value: Option<&String>) -> Bson {
    value.cloned().map(Bson::String).unwrap_or(Bson::Null)
}

pub fn string_field_matches(document: &Document, field: &str, expected: &str) -> bool {
    matches!(document.get_str(field), Ok(actual) if actual == expected)
}

pub fn i64_field_matches(document: &Document, field: &str, expected: i64) -> bool {
    matches!(document.get_i64(field), Ok(actual) if actual == expected)
}

#[cfg(test)]
mod tests;
