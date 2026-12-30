use super::{
    contract::{retained_stream, signed_storage, RetainedStream},
    EvidenceError,
};
use crate::{completeness_contract::digest, sandbox_usage::UsageEvent};
use mongodb::bson::{self, doc, Bson, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stream {
    pub id: String,
    pub source_epoch: String,
    pub namespace: String,
    pub owner: String,
    pub owner_issuer: String,
    pub sandbox_id: String,
    pub created_at: u64,
    pub tracking_started_at: u64,
    pub capture_start: u64,
    pub first_revision: u64,
    pub last_revision: u64,
    pub last_ended_at: u64,
    pub complete_lifecycle: bool,
    pub sequence: u64,
    pub previous_digest: Option<String>,
    pub projected_revision: Option<u64>,
    pub resource: ResourceSnapshot,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceSnapshot {
    pub runtime_id: Option<String>,
    pub runtime_generation: Option<u64>,
    pub home_id: Option<String>,
    pub home_generation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Captured {
    pub stream_id: String,
    pub source: UsageEvent,
    pub previous_revision: Option<u64>,
    pub source_gap: bool,
    pub tracking_started_at: u64,
    pub complete_lifecycle: bool,
    pub resource: ResourceSnapshot,
}

// formal: no decision — Format the SHA-256 digest as storage text.
pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// formal: no decision — Encode the supplied record with the BSON serializer.
pub fn encode<T: Serialize>(record: &T) -> Result<Bson, EvidenceError> {
    bson::serialize_to_bson(record).map_err(|_| EvidenceError::Corrupt)
}

// formal: open — BSON deserialize_from_bson constructs the stored record. The schema check needs a proved predicate. | allocated_payload_keeps_custody_and_signed_fields
pub fn decode<T: DeserializeOwned>(document: &Document) -> Result<T, EvidenceError> {
    if document.get_i64("document_schema_version").ok() != Some(1) {
        return Err(EvidenceError::Corrupt);
    }
    bson::deserialize_from_bson(
        document
            .get("record")
            .cloned()
            .ok_or(EvidenceError::Corrupt)?,
    )
    .map_err(|_| EvidenceError::Corrupt)
}

// formal: core — Convert the BSON signed integer through signed_storage. | allocated_payload_keeps_custody_and_signed_fields
pub fn number(value: u64) -> Result<i64, EvidenceError> {
    signed_storage(value)
}

impl Stream {
    // formal: open — The bson doc macro and serializer supply the persisted record. Field mapping needs a contract. | allocated_payload_keeps_custody_and_signed_fields
    pub fn document(&self) -> Result<Document, EvidenceError> {
        Ok(doc! {"_id":&self.id, "document_schema_version":1_i64,
        "namespace":&self.namespace, "owner":&self.owner, "sandbox_id":&self.sandbox_id,
        "created_at":number(self.created_at)?, "record":encode(self)?})
    }

    // formal: blocked — BSON round-trip and UUID parsing supply the stored identity. retained_stream proves time, revisions and replay head constraints. | allocated_payload_keeps_custody_and_signed_fields
    pub fn read(document: &Document) -> Result<Self, EvidenceError> {
        let stream: Self = decode(document)?;
        if stream.document()? != *document {
            return Err(EvidenceError::Corrupt);
        }
        if !retained_stream(RetainedStream {
            created: stream.created_at,
            tracking_start: stream.tracking_started_at,
            capture_start: stream.capture_start,
            last_ended: stream.last_ended_at,
            first_revision: stream.first_revision,
            last_revision: stream.last_revision,
            sequence: stream.sequence,
            previous_digest_valid: stream.previous_digest.as_deref().map(digest),
            projected_revision: stream.projected_revision,
        }) {
            return Err(EvidenceError::Corrupt);
        }
        for id in [&stream.id, &stream.source_epoch] {
            if uuid::Uuid::parse_str(id)
                .ok()
                .is_none_or(|id| id.get_version_num() != 4)
            {
                return Err(EvidenceError::Corrupt);
            }
        }
        Ok(stream)
    }
}
