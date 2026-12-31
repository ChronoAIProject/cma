//! BSON records and the same-session lookup for retained allocation streams.

use crate::{
    allocated_stream_rules::{
        allocated_record_payload, allocated_stream_continuity, allocated_stream_id_versions,
        allocated_stream_initial_position, allocated_stream_progress, AllocatedStreamAppend,
        AllocatedStreamEnd, StoredStreamProgress,
    },
    measured_bridge_storage::{BridgeResource, BridgeResourceRecord},
    report_view_finish_rules::signed_count,
    sandbox_usage::{SandboxUsage, UsageEvent},
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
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

impl BridgeResourceRecord for ResourceSnapshot {
    // formal: no decision — Borrow the exact runtime and home fields from the persisted resource.
    fn bridge_fields(&self) -> BridgeResource<'_> {
        BridgeResource {
            runtime_id: self.runtime_id.as_ref(),
            runtime_generation: self.runtime_generation,
            home_id: self.home_id.as_ref(),
            home_generation: self.home_generation.as_ref(),
        }
    }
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

#[derive(Debug)]
pub struct InvalidAllocatedRecord;

#[derive(Debug)]
pub enum AllocatedStreamStoreError {
    Driver(mongodb::error::Error),
    Corrupt(InvalidAllocatedRecord),
}

// formal: blocked — sha2::Sha256 and std::fmt encode the existing digest. | allocated_stream_records::allocated_record_keeps_its_stored_shape
pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// formal: blocked — mongodb::bson serializes the supplied record. | allocated_stream_records::allocated_record_keeps_its_stored_shape
pub fn encode<T: Serialize>(record: &T) -> Result<Bson, InvalidAllocatedRecord> {
    mongodb::bson::serialize_to_bson(record).map_err(|_| InvalidAllocatedRecord)
}

// formal: core — Decode the BSON payload selected by the record version rule. | allocated_stream_rules::allocated_record_payload
pub fn decode<T: DeserializeOwned>(document: &Document) -> Result<T, InvalidAllocatedRecord> {
    let record = allocated_record_payload(
        document.get_i64("document_schema_version").ok(),
        document.get("record"),
    )
    .ok_or(InvalidAllocatedRecord)?;
    mongodb::bson::deserialize_from_bson(record.clone()).map_err(|_| InvalidAllocatedRecord)
}

// formal: core — Map signed_count overflow to the existing corruption result. | report_view_finish_rules::signed_count
pub fn number(value: u64) -> Result<i64, InvalidAllocatedRecord> {
    signed_count(value).ok_or(InvalidAllocatedRecord)
}

impl Stream {
    // formal: core — Emit the existing BSON envelope after checking the signed creation coordinate. | report_view_finish_rules::signed_count
    pub fn document(&self) -> Result<Document, InvalidAllocatedRecord> {
        Ok(doc! {"_id":&self.id, "document_schema_version":1_i64,
        "namespace":&self.namespace, "owner":&self.owner, "sandbox_id":&self.sandbox_id,
        "created_at":number(self.created_at)?, "record":encode(self)?})
    }

    // formal: core — The BSON codec and UUID parser supply the original fields and version tags. Apply the verified progress and version rules. | allocated_stream_rules::allocated_stream_progress
    pub fn read(document: &Document) -> Result<Self, InvalidAllocatedRecord> {
        let stream: Self = decode(document)?;
        if stream.document()? != *document {
            return Err(InvalidAllocatedRecord);
        }
        if !allocated_stream_progress(&StoredStreamProgress {
            created_at: stream.created_at,
            tracking_started_at: stream.tracking_started_at,
            capture_start: stream.capture_start,
            last_ended_at: stream.last_ended_at,
            first_revision: stream.first_revision,
            last_revision: stream.last_revision,
            sequence: stream.sequence,
            previous_digest: stream.previous_digest.as_deref(),
            projected_revision: stream.projected_revision,
        }) {
            return Err(InvalidAllocatedRecord);
        }
        let version = |value| {
            uuid::Uuid::parse_str(value)
                .ok()
                .map(|id| id.get_version_num())
        };
        if !allocated_stream_id_versions(version(&stream.id), version(&stream.source_epoch)) {
            return Err(InvalidAllocatedRecord);
        }
        Ok(stream)
    }
}

// formal: core — MongoDB supplies the retained stream in the caller's session. The continuation and initial-position rules determine the permitted reuse or new position. | allocated_stream_rules::allocated_stream_continuity
pub async fn load_allocated_stream(
    streams: &Collection<Document>,
    session: &mut ClientSession,
    namespace: &str,
    owner_issuer: &str,
    state: &SandboxUsage,
    event: &UsageEvent,
    new_ids: impl FnOnce() -> (String, String),
) -> Result<(Stream, bool), AllocatedStreamStoreError> {
    use AllocatedStreamStoreError::{Corrupt, Driver};
    let existing = streams
        .find_one(doc! {
            "namespace": namespace, "sandbox_id": event.sandbox_id.as_str(),
            "created_at": number(state.created_at).map_err(Corrupt)?,
        })
        .session(session)
        .await
        .map_err(Driver)?;
    if let Some(existing) = existing {
        let stream = Stream::read(&existing).map_err(Corrupt)?;
        if !allocated_stream_continuity(
            &AllocatedStreamEnd {
                owner: &stream.owner,
                issuer: &stream.owner_issuer,
                tracking_started_at: stream.tracking_started_at,
                revision: stream.last_revision,
                ended_at: stream.last_ended_at,
            },
            &AllocatedStreamAppend {
                owner: event.owner.as_str(),
                issuer: owner_issuer,
                tracking_started_at: state.tracking_started_at,
                revision: event.revision,
                started_at: event.started_at,
            },
        ) {
            return Err(Corrupt(InvalidAllocatedRecord));
        }
        return Ok((stream, false));
    }
    let (id, source_epoch) = new_ids();
    let initial = allocated_stream_initial_position(state.complete_lifecycle, event.revision);
    Ok((
        Stream {
            id,
            source_epoch,
            namespace: namespace.into(),
            owner: event.owner.as_str().into(),
            owner_issuer: owner_issuer.into(),
            sandbox_id: event.sandbox_id.as_str().into(),
            created_at: state.created_at,
            tracking_started_at: state.tracking_started_at,
            capture_start: event.started_at,
            last_ended_at: event.ended_at,
            first_revision: initial.first_revision,
            last_revision: initial.last_revision,
            complete_lifecycle: initial.complete_lifecycle,
            sequence: initial.sequence,
            previous_digest: initial.previous_digest,
            projected_revision: initial.projected_revision,
            resource: ResourceSnapshot::default(),
        },
        true,
    ))
}
