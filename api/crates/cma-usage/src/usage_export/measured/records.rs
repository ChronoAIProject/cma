use super::{keys, MeasuredFormatError};
use crate::sandbox_metrics::Binding;
use crate::usage_export::measured_rules::{
    measured_identity, measured_stream_valid, MeasuredStreamState,
};
use crate::usage_export::records::{decode, encode, ResourceSnapshot};
use mongodb::bson::{doc, Bson, DateTime, Document};
use serde::{Deserialize, Serialize};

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
    // formal: no decision — Build the stream key from namespace and source.
    pub fn key(&self) -> String {
        keys::stream(&self.namespace, &self.source_stream)
    }

    // formal: no decision — Serialize the initial stream with an empty lease.
    pub fn document(&self) -> Result<Document, MeasuredFormatError> {
        Ok(
            doc! {"_id":keys::id(&self.key()), "document_schema_version":1_i64,
            "record":encode(self)?, "lease_holder":"", "lease_generation":0_i64,
            "lease_until":DateTime::from_millis(0)},
        )
    }

    // formal: core — Decode the BSON record and validate its key, identity, minute positions and head. | usage_export::measured_rules::measured_stream_valid
    pub fn read(row: &Document) -> Result<Self, MeasuredFormatError> {
        let value: Self = decode(row)?;
        let identity_matches = measured_identity(
            keys::key(row)? == value.key(),
            [
                uuid(&value.id),
                uuid(&value.source_stream),
                uuid(&value.source_epoch),
            ],
            [
                !value.namespace.is_empty(),
                !value.owner.is_empty(),
                !value.owner_issuer.is_empty(),
                !value.sandbox_id.is_empty(),
            ],
        );
        if !identity_matches
            || !measured_stream_valid(MeasuredStreamState {
                tracking_start: value.tracking_started_at,
                capture_start: value.capture_start,
                next_minute: value.next_minute,
                replay_minute: value.replay_minute,
                sequence: value.sequence,
                previous_digest_valid: value.previous_digest.as_deref().map(digest),
            })
        {
            return Err(MeasuredFormatError::Corrupt);
        }
        Ok(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FactHead {
    pub fact_id: String,
    pub revision: u64,
    pub event_id: String,
    pub digest: String,
    pub evidence_id: String,
    pub input_digest: String,
    pub resource: ResourceSnapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingProof {
    pub binding: Binding,
    pub resource: ResourceSnapshot,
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

// formal: no decision — Encode a typed inventory record under its BSON key.
pub fn document<T: Serialize>(key: &str, value: &T) -> Result<Document, MeasuredFormatError> {
    Ok(doc! {"_id":keys::id(key),"document_schema_version":1_i64,"record":encode(value)?})
}

// formal: core — Use the export spelling rule including all accepted variant nibbles. | usage_export::contract::export_id
pub fn uuid(value: &str) -> bool {
    super::super::contract::export_id(value)
}

// formal: core — Use the canonical lowercase digest grammar. | completeness_contract::digest
pub fn digest(value: &str) -> bool {
    crate::completeness_contract::digest(value)
}

// formal: no decision — Preserve the bytes in a generic BSON binary value.
pub fn bytes(value: Vec<u8>) -> Bson {
    Bson::Binary(mongodb::bson::Binary {
        subtype: mongodb::bson::spec::BinarySubtype::Generic,
        bytes: value,
    })
}
