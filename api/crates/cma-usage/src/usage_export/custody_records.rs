//! BSON preparation for allocated source custody and delivery producer binding.
use super::{
    allocated_payload::billing_id,
    completeness_rules::retained_text_matches,
    custody_rules::{
        capture_continuation, initial_stream_complete, producer_custody, stream_continues,
        PreviousCapture, StreamWatermark,
    },
    records::{encode, hash, number, Captured, Stream},
    EvidenceError,
};
use crate::sandbox_usage::{SandboxUsage, UsageEvent, UsageEventKind};
use cma_types::operation_keys::DeterministicKeyTree;
use mongodb::bson::{self, doc, Document};
use serde::{Deserialize, Serialize};

pub use super::custody_rules::producer_destination;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Producer {
    #[serde(rename = "_id")]
    id: ProducerId,
    document_schema_version: i64,
    destination: String,
    forbidden: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProducerId {
    usage_transport_namespace: String,
}

// formal: no decision — Encode the namespace as the typed producer key.
pub fn producer_id(namespace: &str) -> Document {
    doc! {"usage_transport_namespace": namespace}
}

// formal: no decision — Encode the version-one producer record with the supplied namespace and destination.
pub fn new_producer(namespace: &str, destination: &str) -> Result<Document, EvidenceError> {
    bson::serialize_to_document(&Producer {
        id: ProducerId {
            usage_transport_namespace: namespace.into(),
        },
        document_schema_version: 1,
        destination: destination.into(),
        forbidden: false,
    })
    .map_err(|_| EvidenceError::Corrupt)
}

// formal: blocked — BSON deserialization supplies the producer header. producer_custody proves exact version, destination and hold binding.
pub fn read_producer(row: Document, destination: &str) -> Result<bool, EvidenceError> {
    let producer: Producer =
        bson::deserialize_from_document(row).map_err(|_| EvidenceError::Corrupt)?;
    producer_custody(
        producer.document_schema_version,
        retained_text_matches(Some(&producer.destination), destination),
        producer.forbidden,
    )
}

// formal: no decision — Encode the typed namespace, destination and schema fence.
pub fn producer_forbid_filter(namespace: &str, destination: &str) -> Document {
    doc! {
        "_id":producer_id(namespace),
        "document_schema_version":1_i64,
        "destination":destination,
        "$expr":{"$and":[
            {"$eq":[{"$type":"$_id"},"object"]},
            {"$eq":[{"$type":"$_id.usage_transport_namespace"},"string"]},
            {"$in":[{"$type":"$document_schema_version"},["int","long"]]},
            {"$eq":[{"$type":"$destination"},"string"]},
        ]},
    }
}

// formal: core — Compare the retained owner and issuer and pass the coordinates to stream_continues.
pub fn stream_matches(
    stream: &Stream,
    issuer: &str,
    state: &SandboxUsage,
    event: &UsageEvent,
) -> bool {
    stream_continues(
        retained_text_matches(Some(&stream.owner), event.owner.as_str()),
        retained_text_matches(Some(&stream.owner_issuer), issuer),
        StreamWatermark {
            tracking_start: stream.tracking_started_at,
            revision: stream.last_revision,
            ended_at: stream.last_ended_at,
        },
        state.tracking_started_at,
        event.revision,
        event.started_at,
    )
}

// formal: core — Encode the stream identity and apply initial_stream_complete to the state and source revision.
pub fn new_stream(
    namespace: &str,
    issuer: &str,
    state: &SandboxUsage,
    event: &UsageEvent,
) -> Stream {
    // Use the same incarnation fields as the stream's unique index.

    let identity =
        DeterministicKeyTree::new(event.sandbox_id.as_str(), namespace, state.created_at);
    Stream {
        id: billing_id(&identity, "allocated-stream", ""),
        source_epoch: billing_id(&identity, "allocated-source", ""),
        namespace: namespace.into(),
        owner: event.owner.as_str().into(),
        owner_issuer: issuer.into(),
        sandbox_id: event.sandbox_id.as_str().into(),
        created_at: state.created_at,
        tracking_started_at: state.tracking_started_at,
        capture_start: event.started_at,
        first_revision: event.revision,
        last_revision: event.revision,
        last_ended_at: event.ended_at,
        complete_lifecycle: initial_stream_complete(state.complete_lifecycle, event.revision),
        sequence: 0,
        previous_digest: None,
        projected_revision: None,
        resource: Default::default(),
    }
}

// formal: blocked — Serde JSON, SHA-256 and BSON encode the capture. capture_continuation proves predecessor and source gap and signed_storage bounds numeric slots.
pub fn capture_document(
    stream: &Stream,
    fresh: bool,
    state: &SandboxUsage,
    event: &UsageEvent,
) -> Result<Document, EvidenceError> {
    let previous = (!fresh).then_some(PreviousCapture {
        revision: stream.last_revision,
        ended_at: stream.last_ended_at,
    });
    let (previous_revision, source_gap) = capture_continuation(
        previous,
        event.revision,
        event.started_at,
        matches!(event.kind, UsageEventKind::Baseline),
    );
    let capture = Captured {
        stream_id: stream.id.clone(),
        source: event.clone(),
        previous_revision,
        source_gap,
        tracking_started_at: state.tracking_started_at,
        complete_lifecycle: state.complete_lifecycle,
        resource: stream.resource.clone(),
    };
    let bytes = serde_json::to_vec(&capture).map_err(|_| EvidenceError::Corrupt)?;
    Ok(doc! {
        "_id":event.transaction_id(), "document_schema_version":1_i64,
        "stream_id":&stream.id, "sandbox_id":event.sandbox_id.as_str(),
        "owner":event.owner.as_str(), "revision":number(event.revision)?,
        "source_digest":hash(&bytes), "record":encode(&capture)?,
        "next_second":number(event.started_at)?, "complete":false,
    })
}
