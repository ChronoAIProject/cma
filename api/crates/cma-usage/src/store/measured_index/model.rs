//! Canonical projection and independently anchored time-bucket manifests.
use super::CaptureError;
use crate::budget_transition_rules::budget_transition_signed_revision;
use crate::completeness_contract;
use crate::measured_index_generation_rules::{
    measured_index_decimal_round_trip, measured_index_key,
    IndexedCertificate, IndexedDayEvidence,
};
use crate::measured_index_model_rules::{
    measured_index_directory, measured_index_envelope, measured_index_legacy_generation,
    measured_index_payload_size,
    measured_index_projection, measured_index_projection_version, measured_index_same_projection,
    measured_index_scope, measured_index_source_kind, measured_index_time_buckets,
    IndexedDirectoryHeader, IndexedEnvelopeField, IndexedProjectionEvidence,
};
use crate::sandbox_metrics::measured_evidence::{CustodyProjection, RetainedObservation};
use mongodb::bson::{doc, Bson, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const HOUR_MS: u64 = 3_600_000;
pub const HOURS_PER_DAY: u64 = 24;
pub const ROOT_ID: &str = "measured-index-generation";
pub(super) const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_SERIES_HOUR_ROWS: usize = 2048;
pub(super) const MAX_DAYS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Building,
    Ready,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Certification {
    pub original_rows: u64,
    pub ordered_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Generation {
    pub generation: u64,
    pub revision: u64,
    pub phase: Phase,
    pub writer_floor_sha256: String,
    pub rows: u64,
    pub cursor: Option<String>,
    pub certification: Option<Certification>,
    pub days: BTreeMap<String, String>,
}

impl Generation {
    // formal: core — Initialize and validate the original legacy generation. | measured_index_model_rules::measured_index_legacy_generation
    pub fn new(generation: u64, writer_floor_sha256: String) -> Result<Self, CaptureError> {
        if !measured_index_legacy_generation(generation, 1, &writer_floor_sha256, false, 0, None) {
            return Err(CaptureError::Corrupt);
        }
        Ok(Self {
            generation,
            revision: 1,
            phase: Phase::Building,
            writer_floor_sha256,
            rows: 0,
            cursor: None,
            certification: None,
            days: BTreeMap::new(),
        })
    }

    // formal: core — Admit the actual legacy generation and its original day directory together. | measured_index_model_rules::measured_index_directory
    pub fn validate(&self) -> Result<(), CaptureError> {
        let certificate = self.certification.as_ref().map(|proof| IndexedCertificate {
            rows: proof.original_rows,
            digest: &proof.ordered_sha256,
        });
        let header = IndexedDirectoryHeader::Legacy {
            generation: self.generation,
            revision: self.revision,
            writer_floor: &self.writer_floor_sha256,
            ready: self.phase == Phase::Ready,
            rows: self.rows,
            certification: certificate,
        };
        day_entries_match(header, &self.days)
            .then_some(())
            .ok_or(CaptureError::Corrupt)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayDirectory {
    pub hours: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HourDirectory {
    pub series: BTreeMap<String, String>,
    /// Scope discovery is derived from canonical source rows, including conflicts.
    pub scopes: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeriesManifest {
    pub leaves: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Projection {
    pub generation: u64,
    pub source_row_id: String,
    pub kind: String,
    pub keys: CustodyProjection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permit_segment: Option<u8>,
}

pub type ReadObservation =
    fn(&Document, &str, bool) -> Result<RetainedObservation, CaptureError>;

impl Projection {
    // formal: core — Route the actual retained kind to the original observation decoder. | measured_index_model_rules::measured_index_source_kind
    pub fn from_source(
        generation: u64,
        source: &Document,
        decode: ReadObservation,
    ) -> Result<Self, CaptureError> {
        let kind = source.get_str("kind").map_err(|_| CaptureError::Corrupt)?;
        let conflict = measured_index_source_kind(kind).ok_or(CaptureError::Corrupt)?;
        let physical = source
            .get_str("physical_sample_id")
            .map_err(|_| CaptureError::Corrupt)?;
        let evidence = decode(source, physical, conflict)?;
        Ok(Self {
            generation,
            source_row_id: source
                .get_str("_id")
                .map_err(|_| CaptureError::Corrupt)?
                .into(),
            kind: kind.into(),
            keys: evidence
                .custody_projection()
                .map_err(|_| CaptureError::Corrupt)?,
            permit_segment: None,
        })
    }

    // formal: core — Keep the original generation and source ID in the projection key. | measured_index_generation_rules::measured_index_key
    pub fn id(&self) -> String {
        measured_index_key(&self.generation.to_string(), &[&self.source_row_id])
    }

    // formal: core — Use the original timestamp and hour width. | measured_index_model_rules::measured_index_time_buckets
    pub fn hour(&self) -> u64 {
        measured_index_time_buckets(self.keys.timestamp_ms, HOUR_MS, HOURS_PER_DAY).0
    }

    // formal: core — Use the original timestamp, hour width and hours per daily bucket. | measured_index_model_rules::measured_index_time_buckets
    pub fn day(&self) -> u64 {
        measured_index_time_buckets(self.keys.timestamp_ms, HOUR_MS, HOURS_PER_DAY).1
    }

    // formal: core — Apply the scope gate to the actual stored owner and Sandbox. | measured_index_model_rules::measured_index_scope
    pub fn scope(&self) -> Result<String, CaptureError> {
        scope_id(&self.keys.owner_id, &self.keys.sandbox_id)
    }

    // formal: core — Emit the original typed BSON fields and the version implied by the actual permit. | measured_index_model_rules::measured_index_projection_version
    pub fn document(&self) -> Result<Document, CaptureError> {
        Ok(doc! {
            "_id": self.id(),
            "schema_version": measured_index_projection_version(self.permit_segment),
            "generation": signed(self.generation)?,
            "source_row_id": &self.source_row_id,
            "series": &self.keys.physical_series_id,
            "hour": signed(self.hour())?,
            "timestamp_ms": signed(self.keys.timestamp_ms)?,
            "scope": self.scope()?,
            "payload": canonical(self)?,
        })
    }

    // formal: core — Check the actual decoded record and all fields of its original BSON envelope. | measured_index_model_rules::measured_index_envelope
    pub fn decode(row: &Document) -> Result<Self, CaptureError> {
        let payload = row.get_str("payload").map_err(|_| CaptureError::Corrupt)?;
        let value: Self = serde_json::from_str(payload).map_err(|_| CaptureError::Corrupt)?;
        if !measured_index_projection(&IndexedProjectionEvidence::from(&value))
            || !envelope_matches(row, &value.document()?, None)
        {
            return Err(CaptureError::Corrupt);
        }
        Ok(value)
    }

    // formal: core — Produce the retained leaf digest over the bounded canonical payload. | measured_index_model_rules::measured_index_payload_size
    pub fn leaf(&self) -> Result<String, CaptureError> {
        digest(self)
    }

    // formal: core — Compare both full projection records while retaining the actual permit. | measured_index_model_rules::measured_index_same_projection
    pub fn verify_source(
        &self,
        source: &Document,
        decode: ReadObservation,
    ) -> Result<(), CaptureError> {
        let mut expected = Self::from_source(self.generation, source, decode)?;
        expected.permit_segment = self.permit_segment;
        measured_index_same_projection(
            &IndexedProjectionEvidence::from(&expected),
            &IndexedProjectionEvidence::from(self),
        )
        .then_some(())
        .ok_or(CaptureError::Corrupt)
    }
}

impl<'a> From<&'a Projection> for IndexedProjectionEvidence<'a> {
    // formal: no decision — Borrow every original projection field without transforming it.
    fn from(value: &'a Projection) -> Self {
        Self {
            generation: value.generation,
            source_row_id: &value.source_row_id,
            kind: &value.kind,
            physical_series_id: &value.keys.physical_series_id,
            physical_sample_id: &value.keys.physical_sample_id,
            timestamp_ms: value.keys.timestamp_ms,
            owner: &value.keys.owner_id,
            sandbox: &value.keys.sandbox_id,
            evidence_digest: &value.keys.evidence_sha256,
            permit_segment: value.permit_segment,
        }
    }
}

// formal: core — Require the exact signed BSON representation for the actual value. | budget_transition_rules::budget_transition_signed_revision
pub fn signed(value: u64) -> Result<i64, CaptureError> {
    budget_transition_signed_revision(value).ok_or(CaptureError::Corrupt)
}

// formal: core — Retain the canonical lowercase digest syntax. | completeness_contract::digest
pub fn valid_digest(value: &str) -> bool {
    completeness_contract::digest(value)
}

// formal: core — Require the retained key to equal the original unsigned parser's canonical rendering. | measured_index_generation_rules::measured_index_decimal_round_trip
pub fn canonical_number(value: &str) -> Option<u64> {
    let rendered = value
        .parse::<u64>()
        .ok()
        .map(|number| (number, number.to_string()));
    measured_index_decimal_round_trip(value, &rendered)
}

// formal: core — Check the actual header and every original day key and digest under the retained bound. | measured_index_model_rules::measured_index_directory
pub(super) fn day_entries_match(
    header: IndexedDirectoryHeader<'_>,
    days: &BTreeMap<String, String>,
) -> bool {
    let entries: Vec<_> = days
        .iter()
        .take(MAX_DAYS + 1)
        .map(|(key, digest)| IndexedDayEvidence {
            key,
            rendered: key
                .parse::<u64>()
                .ok()
                .map(|number| (number, number.to_string())),
            digest,
        })
        .collect();
    measured_index_directory(header, &entries, MAX_DAYS)
}

// formal: core — Compare every canonical required BSON field at its actual key with the exact typed read and cardinality. | measured_index_model_rules::measured_index_envelope
fn envelope_matches(row: &Document, expected: &Document, parent_digest: Option<&str>) -> bool {
    let fields: Vec<_> = expected
        .iter()
        .map(|(key, value)| match value {
            Bson::String(expected) => IndexedEnvelopeField::Text {
                expected,
                observed: row.get_str(key).ok(),
            },
            Bson::Int64(expected) => IndexedEnvelopeField::Long {
                expected: *expected,
                observed: row.get_i64(key).ok(),
            },
            _ => IndexedEnvelopeField::Unsupported,
        })
        .collect();
    measured_index_envelope(
        row.len(),
        &fields,
        parent_digest,
        row.get_str("payload_sha256").ok(),
    )
}

// formal: core — Require both actual scope coordinates before hashing the original canonical tuple. | measured_index_model_rules::measured_index_scope
pub fn scope_id(owner: &str, sandbox: &str) -> Result<String, CaptureError> {
    if !measured_index_scope(owner, sandbox) {
        return Err(CaptureError::Corrupt);
    }
    digest(&(owner, sandbox))
}

// formal: core — Apply the exact byte bound to the original JSON serializer's result. | measured_index_model_rules::measured_index_payload_size
pub(super) fn canonical<T: Serialize>(value: &T) -> Result<String, CaptureError> {
    let payload = serde_json::to_string(value).map_err(|_| CaptureError::Corrupt)?;
    if !measured_index_payload_size(payload.len(), MAX_DOCUMENT_BYTES) {
        return Err(CaptureError::Unavailable);
    }
    Ok(payload)
}

// formal: core — Hash exactly the bounded canonical JSON bytes with the existing SHA-256 library. | measured_index_model_rules::measured_index_payload_size
pub fn digest<T: Serialize>(value: &T) -> Result<String, CaptureError> {
    Ok(format!(
        "{:x}",
        Sha256::digest(canonical(value)?.as_bytes())
    ))
}

// formal: core — Encode the retained legacy envelope with its exact signed generation. | budget_transition_rules::budget_transition_signed_revision
pub fn sealed<T: Serialize>(
    id: &str,
    generation: u64,
    value: &T,
) -> Result<Document, CaptureError> {
    sealed_versioned(id, generation, 1, value)
}

// formal: core — Encode the original envelope with the proved signed generation and canonical payload. | budget_transition_rules::budget_transition_signed_revision
pub fn sealed_versioned<T: Serialize>(
    id: &str,
    generation: u64,
    version: i64,
    value: &T,
) -> Result<Document, CaptureError> {
    Ok(doc! {
        "_id": id,
        "schema_version": version,
        "generation": signed(generation)?,
        "payload_sha256": digest(value)?,
        "payload": canonical(value)?,
    })
}

// formal: core — Open exactly the retained legacy envelope. | measured_index_model_rules::measured_index_envelope
pub fn open<T: Serialize + DeserializeOwned>(
    row: &Document,
    id: &str,
    generation: u64,
    expected: Option<&str>,
) -> Result<T, CaptureError> {
    open_versioned(row, id, generation, 1, expected)
}

// formal: core — Require all canonical decoded envelope fields and the actual expected parent digest. | measured_index_model_rules::measured_index_envelope
pub fn open_versioned<T: Serialize + DeserializeOwned>(
    row: &Document,
    id: &str,
    generation: u64,
    version: i64,
    expected: Option<&str>,
) -> Result<T, CaptureError> {
    let payload = row.get_str("payload").map_err(|_| CaptureError::Corrupt)?;
    let value: T = serde_json::from_str(payload).map_err(|_| CaptureError::Corrupt)?;
    if !envelope_matches(
        row,
        &sealed_versioned(id, generation, version, &value)?,
        expected,
    ) {
        return Err(CaptureError::Corrupt);
    }
    Ok(value)
}

// formal: core — Preserve the legacy day key and both numeric coordinates. | measured_index_generation_rules::measured_index_key
pub fn day_id(generation: u64, day: u64) -> String {
    measured_index_key("day", &[&generation.to_string(), &day.to_string()])
}

// formal: core — Preserve the legacy hourly key and both numeric coordinates. | measured_index_generation_rules::measured_index_key
pub fn hour_id(generation: u64, hour: u64) -> String {
    measured_index_key("hour", &[&generation.to_string(), &hour.to_string()])
}

// formal: core — Preserve the legacy series key with the actual series identifier. | measured_index_generation_rules::measured_index_key
pub fn series_id(generation: u64, hour: u64, series: &str) -> String {
    measured_index_key(
        "series",
        &[&generation.to_string(), &hour.to_string(), series],
    )
}

#[cfg(test)]
mod model_boundary {
    use super::*;

    #[test]
    fn manifest_envelope_requires_exact_bson_types_and_the_parent_digest() {
        let value = serde_json::json!({"rows": [1, 2]});
        let expected = sealed_versioned("manifest", 7, 2, &value).unwrap();
        let digest = expected.get_str("payload_sha256").unwrap();
        let mut fields: Vec<_> = expected
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        fields.reverse();
        let reordered: Document = fields.into_iter().collect();
        assert_eq!(
            open_versioned::<serde_json::Value>(&reordered, "manifest", 7, 2, Some(digest))
                .unwrap(),
            value
        );
        assert!(matches!(
            open_versioned::<serde_json::Value>(&expected, "manifest", 7, 2, Some("other")),
            Err(CaptureError::Corrupt)
        ));
        let mut wrong_type = expected.clone();
        wrong_type.insert("generation", 7_i32);
        assert!(matches!(
            open_versioned::<serde_json::Value>(&wrong_type, "manifest", 7, 2, Some(digest)),
            Err(CaptureError::Corrupt)
        ));
        let mut extra = expected.clone();
        extra.insert("additional", true);
        assert!(matches!(
            open_versioned::<serde_json::Value>(&extra, "manifest", 7, 2, Some(digest)),
            Err(CaptureError::Corrupt)
        ));
    }
}
