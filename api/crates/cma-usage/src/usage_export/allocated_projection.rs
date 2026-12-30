//! Allocated capture custody and outbox publication data.

use super::{
    allocated_projection_rules::{
        capture_index_matches, outbox_fields, projection_decision, stream_contains_capture,
        CaptureIdentity, CaptureIndex, EventScope, ProjectionSource, StreamScope,
    },
    completeness_rules::retained_text_matches,
    records::{decode, hash, Captured, Stream},
    EvidenceError,
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Document};

pub use super::allocated_projection_rules::ProjectionStep;

// formal: blocked — BSON and Serde supply the retained fields and SHA-256 digest. capture_index_matches and retained_text_matches prove the identity and digest checks. | retained_capture_binds_each_indexed_field_to_the_record
pub fn read_capture(document: &Document) -> Result<Captured, EvidenceError> {
    let capture: Captured = decode(document)?;
    let event = &capture.source;
    let index = CaptureIndex {
        id: document.get_str("_id").ok(),
        sandbox: document.get_str("sandbox_id").ok(),
        owner: document.get_str("owner").ok(),
        stream: document.get_str("stream_id").ok(),
        revision: document.get_i64("revision").ok(),
    };
    let identity = CaptureIdentity {
        id: &event.transaction_id(),
        sandbox: event.sandbox_id.as_str(),
        owner: event.owner.as_str(),
        stream: &capture.stream_id,
        revision: event.revision,
    };
    if !capture_index_matches(index, identity) {
        return Err(EvidenceError::Corrupt);
    }
    let bytes = serde_json::to_vec(&capture).map_err(|_| EvidenceError::Corrupt)?;
    if !retained_text_matches(document.get_str("source_digest").ok(), &hash(&bytes)) {
        return Err(EvidenceError::Corrupt);
    }
    Ok(capture)
}

// formal: core — cma-types identifiers and the unannotated BSON record types supply fields to projection_decision. | allocated_projection_keeps_custody_and_hold_order
pub fn decide_projection(
    stream: &Stream,
    capture: &Captured,
) -> Result<ProjectionStep, EvidenceError> {
    let source = &capture.source;
    let in_scope = stream_contains_capture(
        StreamScope {
            owner: &stream.owner,
            sandbox: &stream.sandbox_id,
            first_revision: stream.first_revision,
            last_revision: stream.last_revision,
        },
        source.owner.as_str(),
        source.sandbox_id.as_str(),
        source.revision,
    );
    projection_decision(
        in_scope,
        ProjectionSource {
            gap: capture.source_gap,
            started_at: source.started_at,
            ended_at: source.ended_at,
            running: source.allocation.running,
            disk_gib: source.allocation.disk_gib,
            runtime_id: capture.resource.runtime_id.is_some(),
            runtime_generation: capture.resource.runtime_generation.is_some(),
            home_id: capture.resource.home_id.is_some(),
            home_generation: capture.resource.home_generation.is_some(),
            previous_revision: capture.previous_revision,
        },
        stream.projected_revision,
    )
}

pub struct OutboxAppend {
    pub document: Document,
    pub sequence: u64,
    pub digest: String,
}

// formal: blocked — Canonical JSON, SHA-256 and BSON construct the retained row. outbox_fields proves the size, next sequence, event identity and metadata projection. | allocated_append_preserves_canonical_outbox_bytes
pub fn prepare_append(
    stream: &Stream,
    capture: &Captured,
    part: i64,
    event: &serde_json::Value,
) -> Result<OutboxAppend, EvidenceError> {
    prepare_outbox_append(
        EventScope {
            stream: &stream.id,
            owner: &stream.owner,
            sandbox: &stream.sandbox_id,
            source: &capture.source.transaction_id(),
        },
        part,
        stream.sequence,
        event,
    )
}

// formal: blocked — Canonical JSON, SHA-256 and BSON encode the row. outbox_fields proves the exact storage projection. | measured_usage::measured_publication_prepares_exact_retained_rows
pub(crate) fn prepare_outbox_append(
    scope: EventScope<'_>,
    part: i64,
    previous: u64,
    event: &serde_json::Value,
) -> Result<OutboxAppend, EvidenceError> {
    let bytes = serde_json_canonicalizer::to_vec(event).map_err(|_| EvidenceError::Corrupt)?;
    let fields = outbox_fields(
        scope,
        part,
        previous,
        bytes.len(),
        event["event_id"].as_str(),
    )?;
    let digest = hash(&bytes);
    let document = doc! {
        "_id":fields.event_id,
        "document_schema_version":fields.format,
        "stream_id":fields.scope.stream,
        "owner":fields.scope.owner,
        "sandbox_id":fields.scope.sandbox,
        "sequence":fields.sequence,
        "source_id":fields.scope.source,
        "part":fields.part,
        "digest":&digest,
        "payload":Binary { subtype: BinarySubtype::Generic, bytes },
        "charge_disposition":fields.charge_disposition,
    };
    Ok(OutboxAppend {
        document,
        sequence: fields.sequence as u64,
        digest,
    })
}
