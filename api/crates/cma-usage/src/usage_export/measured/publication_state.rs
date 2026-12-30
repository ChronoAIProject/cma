//! Deterministic choices made before writing a measured publication.

use super::{
    freeze::MeasuredPublication,
    keys,
    preparation::incarnation,
    records::{bytes, FactHead, MeasuredStream},
    MeasuredFormatError,
};
use crate::sandbox_metrics::BindingKind;
use crate::usage_export::{
    allocated_projection::{prepare_outbox_append, OutboxAppend},
    allocated_projection_rules::EventScope,
    measured_preparation_rules::incarnation_matches,
    measured_publication_rules::measured_revision,
    measured_publish_rules::{
        measured_head_matches, measured_input_unchanged, measured_position_update,
        measured_publish_action, MeasuredHead, MeasuredPositions,
    },
    measured_selection::measured_window,
    records::number,
};

use mongodb::bson::{doc, Document};

pub use crate::usage_export::measured_publish_rules::{PublicationAction, PublicationWrite};

// formal: core — Decoded Serde heads supply predecessor coordinates and resources. measured_head_matches, measured_input_unchanged and measured_publish_action govern custody and effects. | measured_usage::measured_publication_chooses_effects_after_predecessor
pub fn publication_action(
    actual: Option<&FactHead>,
    publication: &MeasuredPublication,
    advance: bool,
) -> Option<PublicationAction> {
    let expected = publication.manifest.input.predecessor.as_ref();
    let same_resource = match (actual, expected) {
        (Some(a), Some(b)) => {
            incarnation_matches(
                incarnation(&a.resource, BindingKind::Compute),
                incarnation(&b.resource, BindingKind::Compute),
            ) && incarnation_matches(
                incarnation(&a.resource, BindingKind::Home),
                incarnation(&b.resource, BindingKind::Home),
            )
        }
        _ => false,
    };
    measured_publish_action(
        measured_head_matches(
            actual.map(head_fields),
            expected.map(head_fields),
            same_resource,
        ),
        measured_input_unchanged(
            actual.map(|head| head.input_digest.as_str()),
            publication.result_digest.as_deref(),
        ),
        publication.manifest.hold.is_some(),
        advance,
    )
}

// formal: no decision — Borrow the six retained head coordinates.
fn head_fields(head: &FactHead) -> MeasuredHead<'_> {
    MeasuredHead {
        fact: &head.fact_id,
        revision: head.revision,
        event: &head.event_id,
        digest: &head.digest,
        evidence: &head.evidence_id,
        input: &head.input_digest,
    }
}

// formal: core — Retained Serde stream fields and the caller's bounded minute endpoint feed measured_position_update. measured_window supplies the retention floor. | measured_usage::measured_publication_preserves_replay_progress
pub fn advance_positions(stream: &mut MeasuredStream, replay: bool, minute_end: u64, now: u64) {
    let (_, oldest) = measured_window(now);
    let result = measured_position_update(
        MeasuredPositions {
            next: stream.next_minute,
            replay: stream.replay_minute,
            replay_turn: stream.replay_turn,
        },
        replay,
        minute_end,
        stream.capture_start.max(oldest),
    );
    stream.next_minute = result.next;
    stream.replay_minute = result.replay;
    stream.replay_turn = result.replay_turn;
}

// formal: no decision — Project the manifest digest, stream custody and retained bytes into the BSON row.
pub fn manifest_document(publication: &MeasuredPublication) -> (String, Document) {
    let stream = &publication.manifest.input.stream;
    let id = format!("measured:{}:{}", stream.id, publication.digest);
    let row = doc! {
        "_id":&id,
        "document_schema_version":1_i64,
        "stream_id":&stream.id,
        "owner":&stream.owner,
        "sandbox_id":&stream.sandbox_id,
        "source_id":&publication.digest,
        "part":0_i64,
        "source_digest":&publication.digest,
        "manifest":bytes(publication.bytes.clone()),
    };
    (id, row)
}

// formal: core — signed_storage checks the retained minute before BSON encodes the selected hold. | measured_usage::measured_publication_prepares_exact_retained_rows
pub fn hold_document(
    stream: &MeasuredStream,
    publication: &MeasuredPublication,
) -> Result<Document, MeasuredFormatError> {
    let input = &publication.manifest.input;
    let key = keys::hold(&stream.id, input.minute);
    let minute = number(input.minute).map_err(MeasuredFormatError::Record)?;
    Ok(doc! {
        "_id":keys::id(&key),
        "document_schema_version":1_i64,
        "stream_id":&stream.id,
        "minute":minute,
        "evidence_id":&publication.digest,
        "reason":&publication.manifest.hold,
    })
}

// formal: core — Apply the exact signed successor to the decoded predecessor revision. | measured_usage::measured_publication_prepares_exact_retained_rows
pub fn next_fact_revision(head: Option<&FactHead>) -> Result<u64, MeasuredFormatError> {
    measured_revision(head.map(|head| head.revision)).map_err(|_| MeasuredFormatError::Corrupt)
}

// formal: blocked — Canonical JSON, SHA-256 and BSON encode the row through prepare_outbox_append. outbox_fields proves the storage projection. | measured_usage::measured_publication_prepares_exact_retained_rows
pub fn prepare_measured_append(
    stream: &MeasuredStream,
    source_id: &str,
    part: i64,
    event: &serde_json::Value,
) -> Result<OutboxAppend, MeasuredFormatError> {
    prepare_outbox_append(
        EventScope {
            stream: &stream.id,
            owner: &stream.owner,
            sandbox: &stream.sandbox_id,
            source: source_id,
        },
        part,
        stream.sequence,
        event,
    )
    .map_err(|_| MeasuredFormatError::Corrupt)
}
