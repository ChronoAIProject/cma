//! Version checks and decoding for stored BSON record envelopes.

use bson::{Bson, Document};
use serde::de::DeserializeOwned;

#[path = "record_rules.rs"]
pub(crate) mod rules;

use rules::StoredRecordVersion;

// formal: core — Authorize decoding by the schema version, then preserve the decoder result or missing-record error. | BSON boundary | BSON Document and serde::de::DeserializeOwned | records::rules::record_version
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

// formal: core — Project the BSON schema version and preserve its original diagnostic. | BSON boundary | BSON Document, Bson variants and Display | records::rules::record_version
pub fn require_version(document: &Document, expected_version: i64) -> Result<(), String> {
    let observed = match document.get("document_schema_version") {
        Some(Bson::Int32(version)) => StoredRecordVersion::Int32(*version),
        Some(Bson::Int64(version)) => StoredRecordVersion::Int64(*version),
        Some(version) => StoredRecordVersion::Other(version),
        None => StoredRecordVersion::Missing,
    };
    rules::record_version(observed, expected_version).map_err(|version| match version {
        StoredRecordVersion::Missing => "stored document has no schema version".into(),
        StoredRecordVersion::Int32(found) => {
            format!("unsupported document schema version {}", Bson::Int32(found))
        }
        StoredRecordVersion::Int64(found) => {
            format!("unsupported document schema version {}", Bson::Int64(found))
        }
        StoredRecordVersion::Other(found) => format!("unsupported document schema version {found}"),
    })
}
