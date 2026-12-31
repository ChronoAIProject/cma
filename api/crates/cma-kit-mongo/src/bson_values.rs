use bson::{Bson, Document};
use serde::{de::DeserializeOwned, Serialize};

use crate::integer::{signed_value, unsigned_value};

pub(super) mod rules;

use rules::finish_record_serialization;

// formal: core — Convert a serializable value to BSON and report driver serialization errors verbatim. | BSON boundary | Serialize once with the driver's BSON serializer and supply its original Display renderer. | bson_values::rules::finish_record_serialization
pub fn record_bson<T: Serialize>(record: &T) -> Result<Bson, String> {
    finish_record_serialization(bson::serialize_to_bson(record), |error| error.to_string())
}

// formal: core — Convert to a signed BSON integer or report the original field-specific range error. | integer::signed_value
pub fn signed(value: u64, field: &str) -> Result<i64, String> {
    signed_value(value).ok_or_else(|| format!("{field} exceeds the BSON integer range"))
}

// formal: core — Convert a stored integer to unsigned or report the original field-specific negative error. | integer::unsigned_value
pub fn unsigned(value: i64, field: &str) -> Result<u64, String> {
    unsigned_value(value).ok_or_else(|| format!("{field} must not be negative"))
}

// formal: blocked — Validate the schema and decode the retained record through the BSON driver. | BSON | Preserve the original version and error mapping. | bson_values::a_stored_record_needs_its_exact_version_and_aggregate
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

// formal: blocked — Read the BSON schema field, accepting the stored integer representations. | BSON document version | Keep the exact expected version and error messages. | bson_values::a_stored_version_counts_in_both_integer_widths
pub fn require_version(document: &Document, expected_version: i64) -> Result<(), String> {
    match document.get("document_schema_version") {
        Some(Bson::Int32(version)) if i64::from(*version) == expected_version => Ok(()),
        Some(Bson::Int64(version)) if *version == expected_version => Ok(()),
        Some(version) => Err(format!("unsupported document schema version {version}")),
        None => Err("stored document has no schema version".into()),
    }
}
