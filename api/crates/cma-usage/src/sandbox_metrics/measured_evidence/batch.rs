//! Frozen evidence identity and append-only correction lineage for measured use.
use super::measured_batch_scope::{
    adjacent_intervals, admit_correction, allocation_input, billed_metrics, bind_retained_text,
    complete_allocation, correction_revision, coverage_step, digest_text, evidence_namespace,
    identical_coverage, interval_shape, magnitude_at_most, matches_frozen_request, matching_metric,
    measured_unit, positive_interval, require_correction_change, require_digest_count,
    require_interval_limit, require_metric_sizes, same_allocation_history, same_bytes,
    stream_identity, validate_header, validate_interval_edges, validate_scope,
    validate_successor_fence, watermark_coordinates, AllocationInput, EvidenceIdentity,
    FrozenHistory, IntervalShape, IntervalShapeInput, IntervalStatus, MetricKind, ScopeInput,
};
use super::{
    coverage::{normalize_coverage, CoverageInterval, MeasurementStatus, COVERAGE_POLICY_VERSION},
    digest,
    interval::CustodySample,
};
use crate::sandbox_usage::UsageEvent;
use cma_sandbox_contract::sandbox_metrics::SourceMetric;
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceScope {
    pub owner_id: String,
    pub sandbox_id: String,
    pub window_id: String,
    pub from_ms: u64,
    pub to_ms: u64,
    pub rate_card_id: String,
    pub rate_card_version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrectionReference {
    pub evidence_id: String,
    pub evidence_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationWatermark {
    pub first_revision: u64,
    pub last_revision: u64,
    pub last_source_seq: u64,
    pub history_sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricCoverage {
    pub expected_ms: u64,
    pub measured_ms: u64,
    pub estimated_ms: u64,
    pub pending_ms: u64,
    pub unmapped_ms: u64,
    pub not_running_ms: u64,
    pub not_allocated_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricEvidence {
    pub metric_code: String,
    pub quantity_unit: String,
    pub coverage: MetricCoverage,
    pub intervals: Vec<CoverageInterval>,
    pub interval_sha256: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PayloadV1 {
    measured_evidence_schema_version: u32,
    metric_definition_version: u32,
    coverage_policy_version: u32,
    scope: EvidenceScope,
    source_cutoff_ms: u64,
    allocation_watermark: Option<AllocationWatermark>,
    revision: u64,
    correction_of: Option<CorrectionReference>,
    metrics: Vec<MetricEvidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenEvidence {
    evidence_id: String,
    evidence_sha256: String,
    payload: PayloadV1,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum BatchError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("measured batch scope, cutoff, or evidence is invalid")
    )]
    Invalid,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("measured correction conflicts with the preceding evidence")
    )]
    Conflict,
}

impl EvidenceScope {
    // formal: no decision — Borrow the original four identifiers and copy numerical bounds.
    fn rule_input(&self) -> ScopeInput<'_> {
        ScopeInput {
            owner: self.owner_id.as_bytes(),
            sandbox: self.sandbox_id.as_bytes(),
            window: self.window_id.as_bytes(),
            rate_card: self.rate_card_id.as_bytes(),
            rate_version: self.rate_card_version,
            from_ms: self.from_ms,
            to_ms: self.to_ms,
        }
    }

    // formal: core — Apply the exact identifier and time-bound rule to the original scope. | sandbox_metrics::measured_evidence::measured_batch_scope::validate_scope
    fn validate(&self) -> Result<(), BatchError> {
        validate_scope(self.rule_input())
    }

    // formal: core — Validate the actual scope before encoding the existing stream tuple. | sandbox_metrics::measured_evidence::measured_batch_scope::validate_scope
    pub fn stream_id(&self) -> Result<String, BatchError> {
        self.validate()?;
        // The time bounds define the stream. The original batch pins the
        // provider window label and rate card.
        let identity = stream_identity(&self.owner_id, &self.sandbox_id, self.from_ms, self.to_ms);
        digest(&(
            identity.namespace,
            identity.owner,
            identity.sandbox,
            identity.from,
            identity.to,
        ))
        .map_err(|_| BatchError::Invalid)
    }
}

impl AllocationWatermark {
    // formal: no decision — Supply the retained endpoints, source sequence and digest.
    fn rule_input(&self) -> FrozenHistory<'_> {
        FrozenHistory {
            first: self.first_revision,
            last: self.last_revision,
            last_seq: self.last_source_seq,
            hash: &self.history_sha256,
        }
    }
}

impl CorrectionReference {
    // formal: no decision — Borrow both retained identity strings.
    fn rule_input(&self) -> EvidenceIdentity<'_> {
        EvidenceIdentity {
            id: &self.evidence_id,
            digest: &self.evidence_sha256,
        }
    }
}

impl FrozenEvidence {
    // formal: core — Preserve scope and predecessor admission before freezing the exact evidence. | sandbox_metrics::measured_evidence::measured_batch_scope::admit_correction
    pub fn freeze(
        scope: EvidenceScope,
        cutoff_ms: u64,
        samples: &[CustodySample<'_>],
        allocation: &[UsageEvent],
        previous: Option<&Self>,
    ) -> Result<Self, BatchError> {
        scope.validate()?;
        let intervals = normalize_coverage(
            &scope.owner_id,
            &scope.sandbox_id,
            samples,
            allocation,
            scope.from_ms,
            scope.to_ms,
            cutoff_ms,
        )
        .map_err(|_| BatchError::Invalid)?;
        require_interval_limit(intervals.len())?;
        let (revision, correction_of) = if let Some(previous) = previous {
            previous.validate()?;
            let revision = admit_correction(
                scope.rule_input(),
                previous.payload.scope.rule_input(),
                cutoff_ms,
                previous.payload.source_cutoff_ms,
                previous.revision(),
            )?;
            (revision, Some(previous.reference()))
        } else {
            (correction_revision(None)?, None)
        };
        let payload = PayloadV1 {
            measured_evidence_schema_version: SCHEMA_VERSION,
            metric_definition_version: 1,
            coverage_policy_version: COVERAGE_POLICY_VERSION,
            scope,
            source_cutoff_ms: cutoff_ms,
            allocation_watermark: watermark(allocation)?,
            revision,
            correction_of,
            metrics: metric_evidence(intervals)?,
        };
        if let Some(prior) = previous {
            let prior_history = prior
                .payload
                .allocation_watermark
                .as_ref()
                .map(AllocationWatermark::rule_input);
            let next_history = payload
                .allocation_watermark
                .as_ref()
                .map(AllocationWatermark::rule_input);
            if same_allocation_history(prior_history, next_history) {
                let prior_rows =
                    serde_json::to_vec(&prior.payload.metrics).map_err(|_| BatchError::Invalid)?;
                let next_rows =
                    serde_json::to_vec(&payload.metrics).map_err(|_| BatchError::Invalid)?;
                require_correction_change(&prior_rows, &next_rows, prior_history, next_history)?;
            }
        }
        let evidence_id = evidence_id(&payload)?;
        let evidence_sha256 = digest(&(&evidence_id, &payload)).map_err(|_| BatchError::Invalid)?;
        let result = Self {
            evidence_id,
            evidence_sha256,
            payload,
        };
        result.validate()?;
        Ok(result)
    }

    // formal: core — Apply the proved decode decision to the original inputs. | sandbox_metrics::measured_evidence::measured_batch_scope::same_bytes
    pub fn decode(bytes: &[u8]) -> Result<Self, BatchError> {
        let value: Self = serde_json::from_slice(bytes).map_err(|_| BatchError::Invalid)?;
        value.validate()?;
        let encoded = serde_json::to_vec(&value).map_err(|_| BatchError::Invalid)?;
        if !same_bytes(&encoded, bytes) {
            return Err(BatchError::Invalid);
        }
        Ok(value)
    }

    // formal: core — Admit the original evidence header and then check its retained metric rows in order. | sandbox_metrics::measured_evidence::measured_batch_scope::validate_header
    pub fn validate(&self) -> Result<(), BatchError> {
        let payload = &self.payload;
        payload.scope.validate()?;
        validate_header(
            (
                payload.measured_evidence_schema_version,
                payload.metric_definition_version,
                payload.coverage_policy_version,
            ),
            payload.revision,
            payload
                .correction_of
                .as_ref()
                .map(CorrectionReference::rule_input),
            payload.source_cutoff_ms,
            payload.scope.to_ms,
        )?;
        let expected_id = evidence_id(payload)?;
        bind_retained_text(Some(&self.evidence_id), &expected_id)?;
        let expected_digest =
            digest(&(&self.evidence_id, payload)).map_err(|_| BatchError::Invalid)?;
        bind_retained_text(Some(&self.evidence_sha256), &expected_digest)?;
        let [cpu, memory, volume] = payload.metrics.as_slice() else {
            return Err(BatchError::Invalid);
        };
        require_metric_sizes([
            cpu.intervals.len(),
            memory.intervals.len(),
            volume.intervals.len(),
        ])?;
        for (evidence, kind) in payload.metrics.iter().zip(billed_metrics()) {
            let metric = source_metric(kind);
            bind_retained_text(Some(&evidence.metric_code), metric.usage_stream_code())?;
            bind_retained_text(Some(&evidence.quantity_unit), unit(metric))?;
            let first = evidence.intervals.first().map(|row| row.from_ms);
            let last = evidence.intervals.last().map(|row| row.to_ms);
            validate_interval_edges(first, last, payload.scope.from_ms, payload.scope.to_ms)?;
            for row in &evidence.intervals {
                if !matching_metric(metric_kind(row.metric), metric_kind(metric))
                    || !valid_interval(row)
                {
                    return Err(BatchError::Invalid);
                }
            }
            for pair in evidence.intervals.windows(2) {
                adjacent_intervals(pair[0].to_ms, pair[1].from_ms)?;
            }
            require_digest_count(evidence.intervals.len(), evidence.interval_sha256.len())?;
            for (row, expected) in evidence.intervals.iter().zip(&evidence.interval_sha256) {
                bind_retained_text(digest(row).ok().as_deref(), expected)?;
            }
            if !identical_coverage(
                evidence.coverage.as_fields(),
                coverage(&evidence.intervals).as_fields(),
            ) {
                return Err(BatchError::Invalid);
            }
        }
        Ok(())
    }

    // formal: core — Apply the proved validate successor decision to the original inputs. | sandbox_metrics::measured_evidence::measured_batch_scope::validate_successor_fence
    pub fn validate_successor(&self, prior: &Self) -> Result<(), BatchError> {
        self.validate()?;
        prior.validate()?;
        validate_successor_fence(
            self.payload.scope.rule_input(),
            prior.payload.scope.rule_input(),
            self.payload.source_cutoff_ms,
            prior.payload.source_cutoff_ms,
            self.revision(),
            prior.revision(),
            self.payload
                .correction_of
                .as_ref()
                .map(CorrectionReference::rule_input),
            EvidenceIdentity {
                id: &prior.evidence_id,
                digest: &prior.evidence_sha256,
            },
        )
    }

    // formal: core — Apply the proved matches request decision to the original inputs. | sandbox_metrics::measured_evidence::measured_batch_scope::matches_frozen_request
    pub fn matches_request(
        &self,
        scope: &EvidenceScope,
        cutoff_ms: u64,
        correction: Option<&CorrectionReference>,
    ) -> bool {
        matches_frozen_request(
            self.payload.scope.rule_input(),
            scope.rule_input(),
            self.payload.source_cutoff_ms,
            cutoff_ms,
            self.payload
                .correction_of
                .as_ref()
                .map(CorrectionReference::rule_input),
            correction.map(CorrectionReference::rule_input),
        )
    }

    // formal: no decision — Return the original retained scope.
    pub fn scope(&self) -> &EvidenceScope {
        &self.payload.scope
    }
    // formal: no decision — Return the original retained source cutoff ms.
    pub fn source_cutoff_ms(&self) -> u64 {
        self.payload.source_cutoff_ms
    }
    // formal: no decision — Return the original retained metric definition version.
    pub fn metric_definition_version(&self) -> u32 {
        self.payload.metric_definition_version
    }
    // formal: no decision — Return the original retained allocation watermark.
    pub fn allocation_watermark(&self) -> Option<&AllocationWatermark> {
        self.payload.allocation_watermark.as_ref()
    }
    // formal: no decision — Return the original retained correction of.
    pub fn correction_of(&self) -> Option<&CorrectionReference> {
        self.payload.correction_of.as_ref()
    }
    // formal: no decision — Return the original retained metrics.
    pub fn metrics(&self) -> &[MetricEvidence] {
        &self.payload.metrics
    }
    // formal: no decision — Return the original retained revision.
    pub fn revision(&self) -> u64 {
        self.payload.revision
    }
    // formal: no decision — Return the original retained reference.
    pub fn reference(&self) -> CorrectionReference {
        CorrectionReference {
            evidence_id: self.evidence_id.clone(),
            evidence_sha256: self.evidence_sha256.clone(),
        }
    }
    // formal: no decision — Return the original retained evidence id.
    pub fn evidence_id(&self) -> &str {
        &self.evidence_id
    }
    // formal: no decision — Return the original retained evidence sha256.
    pub fn evidence_sha256(&self) -> &str {
        &self.evidence_sha256
    }
}

// formal: core — Bind the exact stream and revision into the original serialized hash tuple. | sandbox_metrics::measured_evidence::measured_batch_scope::evidence_namespace
fn evidence_id(payload: &PayloadV1) -> Result<String, BatchError> {
    let stream = payload.scope.stream_id()?;
    digest(&evidence_namespace(&stream, payload.revision)).map_err(|_| BatchError::Invalid)
}

// formal: core — Bind the first and last sorted events to the retained source coordinates. | sandbox_metrics::measured_evidence::measured_batch_scope::watermark_coordinates
fn watermark(events: &[UsageEvent]) -> Result<Option<AllocationWatermark>, BatchError> {
    let mut ordered: Vec<_> = events.iter().collect();
    ordered.sort_by_key(|event| event.revision);
    let Some(coordinates) = watermark_coordinates(
        ordered.first().map(|event| event.revision),
        ordered
            .last()
            .map(|event| (event.revision, event.source_seq)),
    ) else {
        return Ok(None);
    };
    Ok(Some(AllocationWatermark {
        first_revision: coordinates.first,
        last_revision: coordinates.last,
        last_source_seq: coordinates.source_seq,
        history_sha256: digest(&ordered).map_err(|_| BatchError::Invalid)?,
    }))
}

// formal: core — Preserve ordered metric selection and the retained per-metric aggregation. | sandbox_metrics::measured_evidence::measured_batch_scope::billed_metrics
fn metric_evidence(intervals: Vec<CoverageInterval>) -> Result<Vec<MetricEvidence>, BatchError> {
    billed_metrics()
        .into_iter()
        .map(|kind| {
            let metric = source_metric(kind);
            let rows: Vec<_> = intervals
                .iter()
                .filter(|row| matching_metric(metric_kind(row.metric), metric_kind(metric)))
                .cloned()
                .collect();
            let interval_sha256 = rows
                .iter()
                .map(digest)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| BatchError::Invalid)?;
            Ok(MetricEvidence {
                metric_code: metric.usage_stream_code().to_owned(),
                quantity_unit: unit(metric).to_owned(),
                coverage: coverage(&rows),
                intervals: rows,
                interval_sha256,
            })
        })
        .collect()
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

// formal: no decision — Restore the metric tag supplied by the billing plan.
fn source_metric(metric: MetricKind) -> SourceMetric {
    match metric {
        MetricKind::Cpu => SourceMetric::CpuCounter,
        MetricKind::Memory => SourceMetric::WorkingSet,
        MetricKind::VolumeUsed => SourceMetric::VolumeUsed,
        MetricKind::VolumeCapacity => SourceMetric::VolumeCapacity,
    }
}

// formal: core — Select the retained billing unit for the source kind. | sandbox_metrics::measured_evidence::measured_batch_scope::measured_unit
fn unit(metric: SourceMetric) -> &'static str {
    measured_unit(metric_kind(metric))
}

// formal: core — Validate the original interval and supply real quantity-decoder observations to the status rule. | sandbox_metrics::measured_evidence::measured_batch_scope::interval_shape
fn valid_interval(row: &CoverageInterval) -> bool {
    let Some(duration) = positive_interval(row.from_ms, row.to_ms) else {
        return false;
    };
    let status = interval_status(row.measurement_status);

    let allocation = match allocation_input(
        row.allocation_revision,
        row.allocation_sha256.as_ref().map(|text| text.as_bytes()),
        row.allocated_quantity.is_some(),
        status,
    ) {
        AllocationInput::Parse => row
            .allocated_quantity
            .as_ref()
            .and_then(|quantity| quantity.checked_ratio()),
        AllocationInput::Missing => None,
        AllocationInput::Refuse => return false,
    };
    if !complete_allocation(
        row.allocation_revision,
        allocation.is_some(),
        row.expected_ms,
        duration,
    ) || row
        .physical_series_sha256
        .as_ref()
        .is_some_and(|id| !digest_text(id.as_bytes()))
        || row.source_references.iter().any(|reference| {
            !digest_text(reference.evidence_sha256.as_bytes())
                || !digest_text(reference.physical_sample_id.as_bytes())
        })
    {
        return false;
    }
    let quantity = row
        .quantity
        .as_ref()
        .and_then(|quantity| quantity.checked_ratio());
    match interval_shape(IntervalShapeInput {
        status,
        duration,
        expected: row.expected_ms,
        metric: metric_kind(row.metric),
        allocation_valid: allocation.is_some(),
        observed_quantity: row.quantity.is_some(),
        physical_series: row.physical_series_sha256.is_some(),
        references: row.source_references.len(),
        derived: row.derivation.is_some(),
    }) {
        IntervalShape::Refuse => false,
        IntervalShape::Unvalued => true,
        IntervalShape::ParseMeasured => quantity.is_some(),
        IntervalShape::CompareEstimated => {
            quantity.zip(allocation).is_some_and(|(quantity, cap)| {
                let left = quantity.numer() * cap.denom();
                let right = cap.numer() * quantity.denom();
                // BigUint emits its unsigned magnitude without leading zero octets.
                magnitude_at_most(&left.to_bytes_be(), &right.to_bytes_be())
            })
        }
    }
}

// formal: no decision — Project the retained measurement status without changing it.
fn interval_status(status: MeasurementStatus) -> IntervalStatus {
    match status {
        MeasurementStatus::Measured => IntervalStatus::Measured,
        MeasurementStatus::Estimated => IntervalStatus::Estimated,
        MeasurementStatus::Pending => IntervalStatus::Pending,
        MeasurementStatus::Unmapped => IntervalStatus::Unmapped,
        MeasurementStatus::NotRunning => IntervalStatus::NotRunning,
        MeasurementStatus::NotAllocated => IntervalStatus::NotAllocated,
    }
}

impl MetricCoverage {
    // formal: no decision — Read the original counters in ledger order.
    fn as_fields(&self) -> [u64; 7] {
        [
            self.expected_ms,
            self.measured_ms,
            self.estimated_ms,
            self.pending_ms,
            self.unmapped_ms,
            self.not_running_ms,
            self.not_allocated_ms,
        ]
    }
}

// formal: core — Accumulate the proved contribution into the exact status slot in order. | sandbox_metrics::measured_evidence::measured_batch_scope::coverage_step
fn coverage(rows: &[CoverageInterval]) -> MetricCoverage {
    let mut sums = [0; 7];
    for row in rows {
        let step = coverage_step(
            &sums,
            row.expected_ms,
            row.from_ms,
            row.to_ms,
            interval_status(row.measurement_status),
        );
        // Preserve the original arithmetic on malformed, caller-constructed rows.
        sums[0] = step.expected.unwrap_or_else(|| sums[0] + row.expected_ms);
        sums[step.slot] = step
            .duration
            .unwrap_or_else(|| sums[step.slot] + (row.to_ms - row.from_ms));
    }
    let [expected_ms, measured_ms, estimated_ms, pending_ms, unmapped_ms, not_running_ms, not_allocated_ms] =
        sums;
    MetricCoverage {
        expected_ms,
        measured_ms,
        estimated_ms,
        pending_ms,
        unmapped_ms,
        not_running_ms,
        not_allocated_ms,
    }
}
