//! Storage envelope for the canonical admission history record.

use crate::{
    admission_history_rules::admission_history_digits, completeness_delivery::first_difference,
};
use cma_types::StoreError;
use mongodb::bson::Document;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub const CHANGE_PREFIX: &str = "admission_ceilings_change:";
pub const CHANGE_UPPER: &str = "admission_ceilings_change;";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeDocument<Record> {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    record: Record,
}

pub struct ChangeCodec<Record> {
    pub schema_version: i64,
    pub require_current: fn(i64) -> Result<(), StoreError>,
    pub validate: fn(&Record) -> Result<(), StoreError>,
    pub revision: fn(&Record) -> u64,
}

// formal: core — Format the exact proved twenty decimal digits after the retained namespace. | admission_history_rules::admission_history_digits
pub fn change_key(revision: u64) -> String {
    let digits = admission_history_digits(revision, 20);
    let mut key = String::from(CHANGE_PREFIX);
    for digit in digits {
        key.push(char::from(digit));
    }
    key
}

// formal: core — Serialize only after the canonical validation and use the proved revision digits for the BSON key. | admission_history_rules::admission_history_digits
pub fn change_document<Record: Clone + Serialize>(
    change: &Record,
    codec: &ChangeCodec<Record>,
) -> Result<Document, StoreError> {
    (codec.validate)(change)?;
    mongodb::bson::serialize_to_document(&ChangeDocument {
        id: change_key((codec.revision)(change)),
        document_schema_version: codec.schema_version,
        record: change.clone(),
    })
    .map_err(|_| StoreError::Malformed("serialize admission change history".into()))
}

// formal: core — Check the canonical BSON schema and record before comparing the complete retained revision key. | completeness_delivery::first_difference
pub fn read_change<Record: DeserializeOwned>(
    document: Document,
    codec: &ChangeCodec<Record>,
) -> Result<Record, StoreError> {
    let row: ChangeDocument<Record> = mongodb::bson::deserialize_from_document(document)
        .map_err(|_| StoreError::Malformed("stored admission change history is invalid".into()))?;
    (codec.require_current)(row.document_schema_version)?;
    (codec.validate)(&row.record)?;
    let expected = change_key((codec.revision)(&row.record));
    if first_difference(row.id.as_bytes(), expected.as_bytes()).is_some() {
        return Err(StoreError::Malformed(
            "admission history identity does not match its revision".into(),
        ));
    }
    Ok(row.record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Change {
        revision: u64,
    }

    const CODEC: ChangeCodec<Change> = ChangeCodec {
        schema_version: 1,
        require_current: |version| {
            if version == 1 {
                Ok(())
            } else {
                Err(StoreError::Malformed("fixture schema".into()))
            }
        },
        validate: |record| {
            if record.revision > 0 {
                Ok(())
            } else {
                Err(StoreError::Malformed("fixture revision".into()))
            }
        },
        revision: |record| record.revision,
    };

    #[test]
    fn retained_admission_history_codec_keeps_the_exact_key_and_error_order() {
        assert_eq!(
            change_key(0),
            "admission_ceilings_change:00000000000000000000"
        );
        assert_eq!(
            change_key(u64::MAX),
            "admission_ceilings_change:18446744073709551615"
        );
        let change = Change { revision: 43 };
        let expected = doc! {
            "_id": "admission_ceilings_change:00000000000000000043",
            "document_schema_version": 1_i64,
            "record": {"revision": 43_i64},
        };
        assert_eq!(change_document(&change, &CODEC).unwrap(), expected);
        assert_eq!(read_change(expected.clone(), &CODEC).unwrap(), change);

        let mut foreign_key = expected.clone();
        foreign_key.insert("_id", "admission_ceilings_change:00000000000000000044");
        assert!(matches!(
            read_change(foreign_key.clone(), &CODEC),
            Err(StoreError::Malformed(reason)) if reason == "admission history identity does not match its revision"
        ));

        foreign_key.insert("record", doc! {"revision": 0_i64});
        assert!(matches!(
            read_change(foreign_key.clone(), &CODEC),
            Err(StoreError::Malformed(reason)) if reason == "fixture revision"
        ));

        foreign_key.insert("document_schema_version", 2_i64);
        assert!(matches!(
            read_change(foreign_key.clone(), &CODEC),
            Err(StoreError::Malformed(reason)) if reason == "fixture schema"
        ));

        foreign_key.insert("foreign_field", true);
        assert!(matches!(
            read_change(foreign_key, &CODEC),
            Err(StoreError::Malformed(reason)) if reason == "stored admission change history is invalid"
        ));
    }
}
