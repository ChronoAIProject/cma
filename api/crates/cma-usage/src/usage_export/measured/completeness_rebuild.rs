//! Retained custody and storage records for measured completeness retries.

use super::{
    freeze::Manifest,
    records::{uuid, FactHead, MeasuredStream},
    MeasuredFormatError,
};
use crate::usage_export::{
    completeness_rules::retained_text_matches,
    measured_rebuild_rules::{
        rebuild_head_allows, rebuild_manifest_matches, rebuild_minute, RebuildCoordinateError,
        RebuildScope,
    },
    records::{encode, hash, number},
};
use mongodb::bson::{doc, DateTime, Document};

pub use crate::usage_export::measured_rebuild_rules::rebuild_delay as outcome_delay;

const KEY: &str = "usage_completeness_rebuild_v1";

// formal: no decision — Encode the BSON key with the hexadecimal minute under the namespace hash.
pub fn rebuild_key(namespace: &str, source: &str, minute: u64) -> Document {
    doc! {(KEY):format!("{}/{source}/{minute:016x}",hash(namespace.as_bytes()))}
}

// formal: no decision — Encode the namespace bounds and the inclusive BSON due-time comparison.
pub fn due_filter(namespace: &str, at: DateTime) -> Document {
    let namespace = hash(namespace.as_bytes());
    doc! {"_id":{"$gte":{(KEY):format!("{namespace}/")},"$lt":{(KEY):format!("{namespace}0")}},
    "due_at":{"$lte":at}}
}

// formal: core — BSON serializes the exact retained head and signed_storage validates the minute. | measured_usage::measured_rebuild_preserves_retained_authority
pub fn retry_fields(
    source: &str,
    minute: u64,
    head: &FactHead,
) -> Result<Document, MeasuredFormatError> {
    Ok(
        doc! {"document_schema_version":1_i64,"source":source,"minute":number(minute)?,"head":encode(head)?},
    )
}

// formal: blocked — BSON getters supply fields and typed key equality. rebuild_minute and export_id prove validation. | measured_usage::measured_rebuild_preserves_retained_authority
pub fn due_target(
    namespace: &str,
    row: &Document,
) -> Result<(String, u64, Document), MeasuredFormatError> {
    let source = row
        .get_str("source")
        .map_err(|_| MeasuredFormatError::Unavailable)?;
    let stored = row
        .get_i64("minute")
        .map_err(|_| MeasuredFormatError::Unavailable)?;
    let minute = rebuild_minute(uuid(source), stored).map_err(|error| match error {
        RebuildCoordinateError::NegativeMinute => MeasuredFormatError::Unavailable,
        RebuildCoordinateError::InvalidScope => MeasuredFormatError::Corrupt,
    })?;
    let id = rebuild_key(namespace, source, minute);
    if row.get_document("_id").ok() != Some(&id) {
        return Err(MeasuredFormatError::Corrupt);
    }
    Ok((source.into(), minute, id))
}

// formal: core — Retained Serde heads supply whole-head equality, fact identity and revisions to rebuild_head_allows. | measured_usage::measured_rebuild_preserves_retained_authority
pub fn head_allows(queued: &FactHead, current: &FactHead) -> bool {
    rebuild_head_allows(
        queued == current,
        retained_text_matches(Some(&queued.fact_id), &current.fact_id),
        queued.revision,
        current.revision,
    )
}

// formal: no decision — Project the two stream identities and the supplied minute into a scope.
fn scope(stream: &MeasuredStream, minute: u64) -> RebuildScope<'_> {
    RebuildScope {
        minute,
        stream: &stream.id,
        source: &stream.source_stream,
        epoch: &stream.source_epoch,
        owner: &stream.owner,
        namespace: &stream.namespace,
    }
}

// formal: blocked — SHA-256, Serde JSON and floating-point measured input require a boundary. retained_text_matches and rebuild_manifest_matches prove the digest and retained scope decisions. | measured_usage::measured_rebuild_preserves_retained_authority
pub fn read_manifest(
    stream: &MeasuredStream,
    minute: u64,
    head: &FactHead,
    bytes: &[u8],
) -> Result<Manifest, MeasuredFormatError> {
    if !retained_text_matches(Some(&hash(bytes)), &head.evidence_id) {
        return Err(MeasuredFormatError::Corrupt);
    }
    let manifest: Manifest =
        serde_json::from_slice(bytes).map_err(|_| MeasuredFormatError::Corrupt)?;
    let input = &manifest.input;
    if !rebuild_manifest_matches(
        manifest.version,
        manifest.hold.is_some(),
        manifest.frozen.is_some(),
        scope(stream, minute),
        scope(&input.stream, input.minute),
        input.resource == head.resource,
    ) {
        return Err(MeasuredFormatError::Corrupt);
    }
    let frozen = manifest
        .frozen
        .as_ref()
        .ok_or(MeasuredFormatError::Corrupt)?;
    let encoded = serde_json::to_vec(&(frozen.fact(), &input.resource))
        .map_err(|_| MeasuredFormatError::Corrupt)?;
    if !retained_text_matches(Some(&hash(&encoded)), &head.input_digest) {
        return Err(MeasuredFormatError::Corrupt);
    }
    Ok(manifest)
}
