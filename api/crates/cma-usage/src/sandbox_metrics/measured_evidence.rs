//! Immutable source observations for a later measured billing ledger.
use super::{Binding, BindingKind, ProofStatus, Range, SOURCE};
use cma_sandbox_contract::sandbox_metrics::{RawPhysicalSeries, SourceMetric};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub mod batch;
pub mod coverage;
pub mod interval;
pub(crate) mod measured_batch_scope;
pub(crate) mod sample_custody;

use measured_batch_scope::{matching_metric, MetricKind};
use sample_custody::{
    admit_captured_duplicate, attribution_lineage, capture_millisecond_bounds, capture_sample,
    checked_capture_bounds, prepare_physical_identity, raw_labels_match,
    retained_observation_header, retained_sample_scope, same_physical_identity, same_series_scope,
    sample_key_fields, verify_attribution_replay, BindingLane, BindingProof, BindingSource,
    CapturedSample, Lineage, PhysicalPlan, RawLabels, ReplayAttribution, SeriesScope,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, PartialEq, Serialize)]
#[serde(transparent)]
pub struct MeasuredObservation(ObservationV1);

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ObservationV1 {
    schema_version: u32,
    source: String,
    metric: SourceMetric,
    timestamp_ms: u64,
    /// The original IEEE 754 bytes preserve the source quantity until normalization.
    source_value_be: [u8; 8],
    physical_sample_id: String,
    mapping_revision: u64,
    binding: Binding,
}

impl MeasuredObservation {
    // formal: no decision — Return the retained key.
    pub fn physical_sample_id(&self) -> &str {
        &self.0.physical_sample_id
    }

    // formal: no decision — Encode and hash the existing complete wire record.
    pub fn evidence_sha256(&self) -> Result<String, EvidenceError> {
        digest(self)
    }

    // formal: core — Encode only the fields of the existing attribution, including its metric-dependent lineage. | sandbox_metrics::measured_evidence::sample_custody::attribution_lineage
    pub fn attribution_id(&self) -> Result<String, EvidenceError> {
        digest(&self.0.attribution())
    }

    /// Call after looking up the physical sample ID. An equivalent attribution
    /// is a replay even when a subsequent proof has a different revision.
    // formal: core — Compare the original observation values and exact attribution. | sandbox_metrics::measured_evidence::sample_custody::verify_attribution_replay
    pub fn verify_replay(&self, incoming: &Self) -> Result<(), EvidenceError> {
        self.0.verify_replay(&incoming.0)
    }
}

/// Canonical searchable keys independently derived from validated custody.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustodyProjection {
    pub physical_series_id: String,
    pub physical_sample_id: String,
    pub timestamp_ms: u64,
    pub owner_id: String,
    pub sandbox_id: String,
    pub evidence_sha256: String,
}

/// A validated durable observation can prove replay without becoming input
/// to the source-capture path.
pub struct RetainedObservation(ObservationV1);

impl RetainedObservation {
    // formal: core — Compare the decoded and recomputed sample IDs before checking digest, time and original value bits. | sandbox_metrics::measured_evidence::sample_custody::retained_sample_scope
    pub fn decode(
        payload: &[u8],
        physical_sample_id: &str,
        evidence_sha256: &str,
    ) -> Result<Self, EvidenceError> {
        let observation: ObservationV1 =
            serde_json::from_slice(payload).map_err(|_| EvidenceError::InvalidSample)?;
        let physical = PhysicalIdentity::for_binding(
            &observation.binding,
            observation.metric,
            observation.mapping_revision,
        )?;
        let expected_id = physical.sample_id(
            &observation.binding,
            observation.metric,
            observation.timestamp_ms,
        )?;
        retained_observation_header(
            observation.schema_version,
            &observation.source,
            SOURCE,
            &observation.physical_sample_id,
            physical_sample_id,
            &expected_id,
        )?;
        let digest = digest(&observation)?;
        retained_sample_scope(
            &digest,
            evidence_sha256,
            observation.timestamp_ms,
            observation.binding.range(u64::MAX),
            u64::from_be_bytes(observation.source_value_be),
        )?;
        Ok(Self(observation))
    }

    // formal: core — Use the checked physical identity and keep the stored search fields. | sandbox_metrics::measured_evidence::sample_custody::prepare_physical_identity
    pub fn custody_projection(&self) -> Result<CustodyProjection, EvidenceError> {
        Ok(CustodyProjection {
            physical_series_id: self.0.series_id()?,
            physical_sample_id: self.0.physical_sample_id.clone(),
            timestamp_ms: self.0.timestamp_ms,
            owner_id: self.0.binding.owner_subject.clone(),
            sandbox_id: self.0.binding.sandbox_id.clone(),
            evidence_sha256: digest(&self.0)?,
        })
    }

    // formal: no decision — Return the stored timestamp.
    pub fn timestamp_ms(&self) -> u64 {
        self.0.timestamp_ms
    }

    // formal: core — Compare the exact source coordinates and derived physical identities. | sandbox_metrics::measured_evidence::sample_custody::same_physical_identity
    pub fn shares_physical_series(&self, other: &Self) -> Result<bool, EvidenceError> {
        self.0.shares_physical_series(&other.0)
    }

    // formal: core — Compare the live input against the retained attribution. | sandbox_metrics::measured_evidence::sample_custody::verify_attribution_replay
    pub fn verify_replay(&self, incoming: &MeasuredObservation) -> Result<(), EvidenceError> {
        self.0.verify_replay(&incoming.0)
    }

    // formal: core — Compare the two retained attributions. | sandbox_metrics::measured_evidence::sample_custody::verify_attribution_replay
    pub fn verify_retained_replay(&self, incoming: &Self) -> Result<(), EvidenceError> {
        self.0.verify_replay(&incoming.0)
    }

    // formal: core — Encode the retained attribution with its metric-dependent lineage. | sandbox_metrics::measured_evidence::sample_custody::attribution_lineage
    pub fn attribution_id(&self) -> Result<String, EvidenceError> {
        digest(&self.0.attribution())
    }
}

#[derive(PartialEq, Serialize)]
struct Attribution<'a> {
    physical_sample_id: &'a str,
    source_value_be: [u8; 8],
    owner_subject: &'a str,
    sandbox_id: &'a str,
    compute_lineage: Option<(Option<u64>, &'a str, &'a str)>,
}

impl ObservationV1 {
    // formal: core — Encode the established identity in the original physical series tuple. | sandbox_metrics::measured_evidence::sample_custody::prepare_physical_identity
    fn series_id(&self) -> Result<String, EvidenceError> {
        let binding = &self.binding;
        let identity = PhysicalIdentity::for_binding(binding, self.metric, self.mapping_revision)?;
        digest(&(
            &self.source,
            &binding.cluster,
            &binding.namespace,
            self.metric,
            identity,
        ))
    }

    // formal: core — Stop on unequal source, metric or labels before evaluating their physical identity. | sandbox_metrics::measured_evidence::sample_custody::same_series_scope
    fn shares_physical_series(&self, other: &Self) -> Result<bool, EvidenceError> {
        if !same_series_scope(&self.series_scope(), &other.series_scope()) {
            return Ok(false);
        }
        let left =
            PhysicalIdentity::for_binding(&self.binding, self.metric, self.mapping_revision)?;
        let right =
            PhysicalIdentity::for_binding(&other.binding, other.metric, other.mapping_revision)?;
        Ok(same_physical_identity(left.plan(), right.plan()))
    }

    // formal: no decision — Borrow the stored source and deployment labels with the corresponding metric tag.
    fn series_scope(&self) -> SeriesScope<'_> {
        SeriesScope {
            source: &self.source,
            metric: metric_kind(self.metric),
            cluster: &self.binding.cluster,
            namespace: &self.binding.namespace,
        }
    }

    // formal: core — Read the original lineage only for a compute metric in the wire attribution. | sandbox_metrics::measured_evidence::sample_custody::attribution_lineage
    fn attribution(&self) -> Attribution<'_> {
        let lineage = attribution_lineage(
            metric_kind(self.metric),
            Lineage {
                generation: self.binding.runtime_generation,
                sandbox_uid: &self.binding.native_sandbox_uid,
                claim_uid: &self.binding.claim_uid,
            },
        );
        Attribution {
            physical_sample_id: &self.physical_sample_id,
            source_value_be: self.source_value_be,
            owner_subject: &self.binding.owner_subject,
            sandbox_id: &self.binding.sandbox_id,
            compute_lineage: lineage
                .map(|value| (value.generation, value.sandbox_uid, value.claim_uid)),
        }
    }

    // formal: core — Compare actual retained IDs, value bytes, owner, Sandbox and optional lineage. | sandbox_metrics::measured_evidence::sample_custody::verify_attribution_replay
    fn verify_replay(&self, incoming: &Self) -> Result<(), EvidenceError> {
        let previous = self.attribution();
        let next = incoming.attribution();
        let [previous, next] = [&previous, &next].map(|record| ReplayAttribution {
            id: record.physical_sample_id,
            value: &record.source_value_be,
            owner: record.owner_subject,
            sandbox: record.sandbox_id,
            lineage: record
                .compute_lineage
                .map(|(generation, sandbox_uid, claim_uid)| Lineage {
                    generation,
                    sandbox_uid,
                    claim_uid,
                }),
        });
        verify_attribution_replay(&previous, &next)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum EvidenceError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("measured sample lacks verified physical attribution")
    )]
    Attribution,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("measured source sample or range is invalid")
    )]
    InvalidSample,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("physical sample has conflicting observations or attribution")
    )]
    ConflictingObservation,
}

/// Capture one metric for one retained binding. Other bindings for the same
/// physical sample must converge through the stable ID and replay check.
// formal: core — Use the checked binding, labels and capture window before retaining each exact sample. | sandbox_metrics::measured_evidence::sample_custody::capture_sample
pub fn capture_observations(
    binding: &Binding,
    mapping_revision: u64,
    metric: SourceMetric,
    series: &[RawPhysicalSeries],
    requested: Range,
) -> Result<Vec<MeasuredObservation>, EvidenceError> {
    let physical = PhysicalIdentity::for_binding(binding, metric, mapping_revision)?;
    checked_capture_bounds(requested)?;
    let proof = binding.range(requested.to).intersect(requested);
    let milliseconds = millisecond_bounds(proof)?;
    let mut values = BTreeMap::new();
    for source in series {
        if !matching_metric(metric_kind(source.metric()), metric_kind(metric))
            || !physical.matches(binding, source)
        {
            return Err(EvidenceError::Attribution);
        }
        for sample in source.samples() {
            match capture_sample(milliseconds, sample.timestamp_ms, sample.value.to_bits()) {
                CapturedSample::Skip => continue,
                CapturedSample::Refuse => return Err(EvidenceError::InvalidSample),
                CapturedSample::Insert => {}
            }
            let value = sample.value.to_be_bytes();
            admit_captured_duplicate(values.insert(sample.timestamp_ms, value), &value)?;
        }
    }
    values
        .into_iter()
        .map(|(timestamp_ms, source_value_be)| {
            let physical_sample_id = physical.sample_id(binding, metric, timestamp_ms)?;
            Ok(MeasuredObservation(ObservationV1 {
                schema_version: SCHEMA_VERSION,
                source: SOURCE.into(),
                metric,
                timestamp_ms,
                source_value_be,
                physical_sample_id,
                mapping_revision,
                binding: binding.clone(),
            }))
        })
        .collect()
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PhysicalIdentity<'a> {
    Compute {
        pod_uid: &'a str,
        container_id: &'a str,
    },
    Home {
        #[serde(rename = "pvc_uid")]
        volume_uid: &'a str,
    },
}

impl<'a> PhysicalIdentity<'a> {
    // formal: core — Encode the original sample key tuple in its canonical field order. | sandbox_metrics::measured_evidence::sample_custody::sample_key_fields
    fn sample_id(
        &self,
        binding: &Binding,
        metric: SourceMetric,
        timestamp_ms: u64,
    ) -> Result<String, EvidenceError> {
        let key = sample_key_fields(SOURCE, &binding.cluster, &binding.namespace, timestamp_ms);
        digest(&(key.0, key.1, key.2, metric, self, key.3))
    }

    // formal: core — Require actual binding coordinates and matching metric before serializing the physical identity. | sandbox_metrics::measured_evidence::sample_custody::prepare_physical_identity
    fn for_binding(
        binding: &'a Binding,
        metric: SourceMetric,
        mapping_revision: u64,
    ) -> Result<Self, EvidenceError> {
        let input = BindingSource {
            id: &binding.id,
            schema: binding.schema_version,
            revision: binding.revision,
            proof_version: binding.proof_version,
            proof: match binding.proof_status {
                ProofStatus::Verified => BindingProof::Verified,
                ProofStatus::Unattributed => BindingProof::Unattributed,
            },
            owner: &binding.owner_subject,
            sandbox: &binding.sandbox_id,
            cluster: &binding.cluster,
            namespace: &binding.namespace,
            lane: match binding.kind {
                BindingKind::Compute => BindingLane::Compute,
                BindingKind::Home => BindingLane::Home,
            },
            runtime_generation: binding.runtime_generation,
            pod_uid: binding.pod_uid.as_deref(),
            container_id: binding.runtime_container_id.as_deref(),
            volume_uid: &binding.volume_uid,
        };
        Ok(
            match prepare_physical_identity(&input, mapping_revision, metric_kind(metric))? {
                PhysicalPlan::Compute {
                    pod_uid,
                    container_id,
                } => Self::Compute {
                    pod_uid,
                    container_id,
                },
                PhysicalPlan::Home { volume_uid } => Self::Home { volume_uid },
            },
        )
    }

    // formal: no decision — Copy the matching physical identity variant and its fields.
    fn plan(&self) -> PhysicalPlan<'a> {
        match *self {
            Self::Compute {
                pod_uid,
                container_id,
            } => PhysicalPlan::Compute {
                pod_uid,
                container_id,
            },
            Self::Home { volume_uid } => PhysicalPlan::Home { volume_uid },
        }
    }

    // formal: core — Match the original series name, scope and physical labels using the checked identity. | sandbox_metrics::measured_evidence::sample_custody::raw_labels_match
    fn matches(&self, binding: &Binding, source: &RawPhysicalSeries) -> bool {
        raw_labels_match(
            self.plan(),
            (binding.pod_name.as_deref(), &binding.volume_name),
            &binding.cluster,
            &binding.namespace,
            source.name(),
            RawLabels {
                cluster: source.label("cluster"),
                namespace: source.label("namespace"),
                pod_uid: source.label("pod_uid"),
                container_id: source.label("container_id"),
                volume_uid: source.label(cma_sandbox_contract::sandbox_metrics::VOLUME_UID_LABEL),
            },
        )
    }
}

// formal: core — Convert both exact endpoints from seconds and refuse millisecond overflow. | sandbox_metrics::measured_evidence::sample_custody::capture_millisecond_bounds
fn millisecond_bounds(range: Range) -> Result<(u64, u64), EvidenceError> {
    capture_millisecond_bounds(range)
}

// formal: no decision — Project the exact source metric tag.
fn metric_kind(metric: SourceMetric) -> MetricKind {
    match metric {
        SourceMetric::CpuCounter => MetricKind::Cpu,
        SourceMetric::WorkingSet => MetricKind::Memory,
        SourceMetric::VolumeUsed => MetricKind::VolumeUsed,
        SourceMetric::VolumeCapacity => MetricKind::VolumeCapacity,
    }
}

// formal: no decision — Encode the supplied wire value through the existing canonical hash implementation.
fn digest(value: &impl Serialize) -> Result<String, EvidenceError> {
    cma_types::content_digest(value).map_err(|_| EvidenceError::InvalidSample)
}

#[cfg(test)]
mod tests;
