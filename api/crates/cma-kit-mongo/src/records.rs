//! Version checks and decoding for stored BSON record envelopes.

use bson::{Bson, Document};
use serde::de::DeserializeOwned;

pub fn read_record<T: DeserializeOwned>(
    document: &Document,
    expected_version: i64,
) -> Result<T, String> {
    require_version(document, expected_version)?;
    let record = document
        .get("record")
        .cloned()
        .ok_or_else(|| "stored document has no aggregate record".to_string())?;
    bson::deserialize_from_bson(record).map_err(|error| error.to_string())
}

pub fn require_version(document: &Document, expected_version: i64) -> Result<(), String> {
    match document.get("document_schema_version") {
        Some(Bson::Int32(version)) if i64::from(*version) == expected_version => Ok(()),
        Some(Bson::Int64(version)) if *version == expected_version => Ok(()),
        Some(version) => Err(format!("unsupported document schema version {version}")),
        None => Err("stored document has no schema version".into()),
    }
}
