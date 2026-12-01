//! User-facing projection of one retained measured evidence window.
use super::{
    measured_evidence::{
        batch::{CorrectionReference, FrozenEvidence, MetricCoverage, MetricEvidence},
        coverage::{CoverageReason, ExactQuantity, MeasurementStatus, QuantityDerivation},
    },
    query::opaque_id,
    MetricsError, Result,
};
use num_bigint::BigUint;
use num_rational::Ratio;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptQuery {
    pub at_ms: u64,
    pub revision: Option<u64>,
}

impl ReceiptQuery {
    pub(super) fn validate(self, sandbox: &str) -> Result<()> {
        // Endpoints use UTC milliseconds that both Rust and browser Date can represent.
        if !opaque_id(sandbox, "sbx_")
            || self.at_ms > 8_640_000_000_000_000
            || self
                .revision
                .is_some_and(|revision| !(1..=128).contains(&revision))
        {
            return Err(MetricsError::Invalid(
                "Invalid usage receipt period or revision.".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct ReceiptView {
    pub schema_version: u32,
    pub receipt: Option<FrozenEvidenceReceipt>,
}

#[derive(Debug, Serialize)]
pub struct FrozenEvidenceReceipt {
    pub source_kind: &'static str,
    pub coverage_basis: &'static str,
    pub sandbox_id: String,
    pub owner_id: String,
    pub from_ms: u64,
    pub to_ms: u64,
    pub source_cutoff_ms: u64,
    pub evidence_id: String,
    pub evidence_sha256: String,
    pub revision: u64,
    pub correction_of: Option<CorrectionReference>,
    pub metric_definition_version: u32,
    pub metrics: Vec<ReceiptMetric>,
}

#[derive(Debug, Serialize)]
pub struct ReceiptMetric {
    pub metric_code: String,
    pub unit: String,
    pub coverage: MetricCoverage,
    pub measured_quantity: Option<ExactQuantity>,
    pub estimated_quantity: Option<ExactQuantity>,
    pub known_subtotal: Option<ExactQuantity>,
    pub complete_quantity: Option<ExactQuantity>,
    pub intervals: Vec<ReceiptInterval>,
}

#[derive(Debug, Serialize)]
pub struct ReceiptInterval {
    pub from_ms: u64,
    pub to_ms: u64,
    pub measurement_status: MeasurementStatus,
    pub measured_quantity: Option<ExactQuantity>,
    pub estimated_quantity: Option<ExactQuantity>,
    pub allocation_cap: Option<ExactQuantity>,
    pub expected_ms: u64,
    pub derivation: Option<QuantityDerivation>,
    pub reason: Option<CoverageReason>,
}

impl TryFrom<&FrozenEvidence> for FrozenEvidenceReceipt {
    type Error = MetricsError;

    fn try_from(evidence: &FrozenEvidence) -> Result<Self> {
        let scope = evidence.scope();
        Ok(Self {
            source_kind: "measured_evidence",
            coverage_basis: "wall_time_ms",
            sandbox_id: scope.sandbox_id.clone(),
            owner_id: scope.owner_id.clone(),
            from_ms: scope.from_ms,
            to_ms: scope.to_ms,
            source_cutoff_ms: evidence.source_cutoff_ms(),
            evidence_id: evidence.evidence_id().into(),
            evidence_sha256: evidence.evidence_sha256().into(),
            revision: evidence.revision(),
            correction_of: evidence.correction_of().cloned(),
            metric_definition_version: evidence.metric_definition_version(),
            metrics: evidence
                .metrics()
                .iter()
                .map(ReceiptMetric::try_from)
                .collect::<Result<Vec<_>>>()?,
        })
    }
}

impl TryFrom<&MetricEvidence> for ReceiptMetric {
    type Error = MetricsError;

    fn try_from(metric: &MetricEvidence) -> Result<Self> {
        let amounts = |status| {
            metric
                .intervals
                .iter()
                .filter(move |row| row.measurement_status == status)
                .filter_map(|row| row.quantity.as_ref())
        };
        let measured = subtotal(amounts(MeasurementStatus::Measured))?;
        let estimated = subtotal(amounts(MeasurementStatus::Estimated))?;
        let known = subtotal(
            [measured.as_ref(), estimated.as_ref()]
                .into_iter()
                .flatten(),
        )?;
        let complete = metric.coverage.pending_ms == 0 && metric.coverage.unmapped_ms == 0;
        Ok(Self {
            metric_code: metric.metric_code.clone(),
            unit: metric.quantity_unit.clone(),
            coverage: metric.coverage.clone(),
            measured_quantity: measured,
            estimated_quantity: estimated,
            complete_quantity: if complete { known.clone() } else { None },
            known_subtotal: known,
            intervals: metric
                .intervals
                .iter()
                .map(|row| {
                    let (measured_quantity, estimated_quantity) = match row.measurement_status {
                        MeasurementStatus::Measured => (row.quantity.clone(), None),
                        MeasurementStatus::Estimated => (None, row.quantity.clone()),
                        _ => (None, None),
                    };
                    ReceiptInterval {
                        from_ms: row.from_ms,
                        to_ms: row.to_ms,
                        measurement_status: row.measurement_status,
                        measured_quantity,
                        estimated_quantity,
                        allocation_cap: row.allocated_quantity.clone(),
                        expected_ms: row.expected_ms,
                        derivation: row.derivation,
                        reason: row.reason,
                    }
                })
                .collect(),
        })
    }
}

fn subtotal<'a>(values: impl Iterator<Item = &'a ExactQuantity>) -> Result<Option<ExactQuantity>> {
    let mut total: Option<Ratio<BigUint>> = None;
    for value in values {
        let mut next = value.checked_ratio().ok_or(MetricsError::Unavailable)?;
        if let Some(previous) = total {
            next += previous;
        }
        // Bound exact arithmetic and preserve the public quantity's digit limit.
        if next.numer().bits() > 1330 || next.denom().bits() > 1330 {
            return Err(MetricsError::Unavailable);
        }
        total = Some(next);
    }
    total
        .map(|total| {
            let quantity = ExactQuantity::from(total);
            if quantity.numerator.len() > 400 || quantity.denominator.len() > 400 {
                return Err(MetricsError::Unavailable);
            }
            Ok(quantity)
        })
        .transpose()
}
