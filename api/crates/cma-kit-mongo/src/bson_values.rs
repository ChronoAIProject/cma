use bson::{Bson, Document};
use serde::{de::DeserializeOwned, Serialize};

use crate::integer::{signed_value, unsigned_value};

pub(super) mod rules;

use rules::{finish_record_serialization, RecordRefusal, StoredRecordVersion};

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

// formal: core — Decode the aggregate record only of a document with the expected version. | BSON Document and serde::de::DeserializeOwned | Keep every refusal text and the result of the decoder. Also decided by bson_values::rules::record_version. | bson_values::rules::stored_record
pub fn read_record<T: DeserializeOwned>(
    document: &Document,
    expected_version: i64,
) -> Result<T, String> {
    let version = require_version(document, expected_version);
    let record =
        rules::stored_record(version, document.get("record")).map_err(|refusal| match refusal {
            RecordRefusal::Version(error) => error,
            RecordRefusal::MissingRecord => "stored document has no aggregate record".into(),
        })?;
    bson::deserialize_from_bson(record.clone()).map_err(|error| error.to_string())
}

// formal: core — Project the BSON schema version and preserve its original diagnostic. | BSON boundary | BSON Document, Bson variants and Display | bson_values::rules::record_version
pub fn require_version(document: &Document, expected_version: i64) -> Result<(), String> {
    rules::record_version(stored_version(document), expected_version).map_err(|version| {
        match version {
            StoredRecordVersion::Missing => "stored document has no schema version".into(),
            StoredRecordVersion::Int32(found) => {
                format!("unsupported document schema version {}", Bson::Int32(found))
            }
            StoredRecordVersion::Int64(found) => {
                format!("unsupported document schema version {}", Bson::Int64(found))
            }
            StoredRecordVersion::Other(found) => {
                format!("unsupported document schema version {found}")
            }
        }
    })
}

// formal: blocked — Tell the two BSON integers of a stored version from every other value. | BSON Document and Bson variants | Only the type is read here. The rule compares the number. | bson_values::only_the_two_bson_integers_are_a_stored_version
fn stored_version(document: &Document) -> StoredRecordVersion<&Bson> {
    match document.get("document_schema_version") {
        Some(Bson::Int32(version)) => StoredRecordVersion::Int32(*version),
        Some(Bson::Int64(version)) => StoredRecordVersion::Int64(*version),
        Some(version) => StoredRecordVersion::Other(version),
        None => StoredRecordVersion::Missing,
    }
}
