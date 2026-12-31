use super::measured_export_keys::{self as keys, KeyError};
use crate::measured_record_rules::{
    current_measured_schema, measured_id, measured_schema_version, measured_stream_admitted,
    MeasuredStreamFields,
};
use crate::sandbox_metrics::{measured_evidence::measured_batch_scope::digest_text, Binding};
use mongodb::bson::{self, doc, Bson, DateTime, Document};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasuredRecordError {
    Record,
    Unavailable,
    Corrupt,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredStream {
    pub id: String,
    pub source_stream: String,
    pub source_epoch: String,
    pub namespace: String,
    pub owner: String,
    pub owner_issuer: String,
    pub sandbox_id: String,
    pub capture_start: u64,
    pub tracking_started_at: u64,
    pub next_minute: u64,
    pub replay_minute: u64,
    pub replay_turn: bool,
    pub sequence: u64,
    pub previous_digest: Option<String>,
}

impl MeasuredStream {
    // formal: no decision — Encode the namespace and source using the inventory stream key format.
    pub fn key(&self) -> String {
        keys::stream(&self.namespace, &self.source_stream)
    }

    // formal: core — Encode the original stream record under its typed key and initialize its lease. | measured_record_rules::current_measured_schema
    pub fn document(&self) -> Result<Document, MeasuredRecordError> {
        Ok(doc! {
            "_id": keys::id(&self.key()),
            "document_schema_version": current_measured_schema(),
            "record": bson::serialize_to_bson(self).map_err(|_| MeasuredRecordError::Record)?,
            "lease_holder": "",
            "lease_generation": 0_i64,
            "lease_until": DateTime::from_millis(0),
        })
    }

    // formal: core — BSON supplies the retained schema, stored key and exact typed record fields. | measured_record_rules::measured_stream_admitted
    pub fn read(row: &Document) -> Result<Self, MeasuredRecordError> {
        if !measured_schema_version(row.get_i64("document_schema_version").ok()) {
            return Err(MeasuredRecordError::Record);
        }
        let value: Self = bson::deserialize_from_bson(
            row.get("record")
                .cloned()
                .ok_or(MeasuredRecordError::Record)?,
        )
        .map_err(|_| MeasuredRecordError::Record)?;
        let stored_key = keys::key(row).map_err(|error| match error {
            KeyError::Unavailable => MeasuredRecordError::Unavailable,
            KeyError::Corrupt => MeasuredRecordError::Corrupt,
        })?;
        if !measured_stream_admitted(
            stored_key,
            &MeasuredStreamFields {
                id: &value.id,
                source: &value.source_stream,
                epoch: &value.source_epoch,
                namespace: &value.namespace,
                owner: &value.owner,
                issuer: &value.owner_issuer,
                sandbox: &value.sandbox_id,
                tracking: value.tracking_started_at,
                capture: value.capture_start,
                next: value.next_minute,
                replay: value.replay_minute,
                sequence: value.sequence,
                previous: value.previous_digest.as_deref(),
            },
        ) {
            return Err(MeasuredRecordError::Corrupt);
        }
        Ok(value)
    }
}

#[derive(Clone, Debug)]
pub struct MeasuredLease {
    pub stream: MeasuredStream,
    pub holder: String,
    pub generation: i64,
    pub now: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FactHead<Resource> {
    pub fact_id: String,
    pub revision: u64,
    pub event_id: String,
    pub digest: String,
    pub evidence_id: String,
    pub input_digest: String,
    pub resource: Resource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingProof<Resource> {
    pub binding: Binding,
    pub resource: Resource,
    pub verified_from: u64,
    pub verified_until: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authority {
    pub namespace: String,
    pub owner_issuer: String,
    pub capture_start: u64,
    pub after: Option<String>,
}

// formal: core — Write the current schema and encode the exact record and typed key. | measured_record_rules::current_measured_schema
pub fn document<T: Serialize>(key: &str, value: &T) -> Result<Document, MeasuredRecordError> {
    Ok(doc! {
        "_id": keys::id(key),
        "document_schema_version": current_measured_schema(),
        "record": bson::serialize_to_bson(value).map_err(|_| MeasuredRecordError::Record)?,
    })
}

// formal: core — Delegate the retained UUID spelling and version check. | measured_record_rules::measured_id
pub fn uuid(value: &str) -> bool {
    measured_id(value)
}

// formal: core — Delegate the canonical lowercase digest grammar. | sandbox_metrics::measured_evidence::measured_batch_scope::digest_text
pub fn digest(value: &str) -> bool {
    digest_text(value.as_bytes())
}

// formal: no decision — Store the original bytes in a generic BSON binary value.
pub fn bytes(value: Vec<u8>) -> Bson {
    Bson::Binary(bson::Binary {
        subtype: bson::spec::BinarySubtype::Generic,
        bytes: value,
    })
}
