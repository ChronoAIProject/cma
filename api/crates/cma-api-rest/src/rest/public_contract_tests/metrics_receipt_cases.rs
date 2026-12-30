use layer2_core::sandbox_metrics::{
    measured_evidence::{
        batch::{CorrectionReference, MetricCoverage},
        coverage::{CoverageReason, ExactQuantity, MeasurementStatus, QuantityDerivation},
    },
    FrozenEvidenceReceipt, ReceiptInterval, ReceiptMetric, ReceiptQuery,
};

const START: u64 = 1_000_000;
const END: u64 = 1_060_000;

fn quantity(numerator: &str, denominator: &str) -> ExactQuantity {
    ExactQuantity {
        numerator: numerator.into(),
        denominator: denominator.into(),
    }
}

fn interval(from_ms: u64, to_ms: u64, measurement_status: MeasurementStatus) -> ReceiptInterval {
    ReceiptInterval {
        from_ms,
        to_ms,
        measurement_status,
        measured_quantity: None,
        estimated_quantity: None,
        allocation_cap: None,
        expected_ms: to_ms - from_ms,
        derivation: None,
        reason: None,
    }
}

pub(super) fn read(query: ReceiptQuery) -> Option<FrozenEvidenceReceipt> {
    let revision = query.revision.unwrap_or(2);
    if !(START..END).contains(&query.at_ms) || !matches!(revision, 1 | 2) {
        return None;
    }
    let corrected = revision == 2;
    let observed_zero = quantity("0", "1");
    let estimate = quantity(if corrected { "1" } else { "2" }, "3");
    let cpu_cap = quantity("20", "1");
    let memory = quantity("9007199254740993", "1");

    Some(FrozenEvidenceReceipt {
        source_kind: "measured_evidence",
        coverage_basis: "wall_time_ms",
        sandbox_id: super::SANDBOX.into(),
        owner_id: "owner".into(),
        from_ms: START,
        to_ms: END,
        source_cutoff_ms: if corrected { 1_120_000 } else { 1_090_000 },
        evidence_id: if corrected { "c" } else { "a" }.repeat(64),
        evidence_sha256: if corrected { "d" } else { "b" }.repeat(64),
        revision,
        correction_of: corrected.then(|| CorrectionReference {
            evidence_id: "a".repeat(64),
            evidence_sha256: "b".repeat(64),
        }),
        metric_definition_version: 1,
        metrics: vec![
            ReceiptMetric {
                metric_code: "cma.sandbox.cpu.runtime_core_seconds".into(),
                unit: "core_seconds".into(),
                coverage: MetricCoverage {
                    expected_ms: 60_000,
                    measured_ms: 20_000,
                    estimated_ms: 20_000,
                    pending_ms: 20_000,
                    ..Default::default()
                },
                measured_quantity: Some(observed_zero.clone()),
                estimated_quantity: Some(estimate.clone()),
                known_subtotal: Some(estimate.clone()),
                complete_quantity: None,
                intervals: vec![
                    ReceiptInterval {
                        measured_quantity: Some(observed_zero),
                        allocation_cap: Some(cpu_cap.clone()),
                        derivation: Some(QuantityDerivation::CounterDelta),
                        ..interval(START, START + 20_000, MeasurementStatus::Measured)
                    },
                    ReceiptInterval {
                        estimated_quantity: Some(estimate),
                        allocation_cap: Some(cpu_cap.clone()),
                        derivation: Some(QuantityDerivation::NeighboringRates),
                        ..interval(START + 20_000, START + 40_000, MeasurementStatus::Estimated)
                    },
                    ReceiptInterval {
                        allocation_cap: Some(cpu_cap),
                        reason: Some(CoverageReason::NoObservation),
                        ..interval(START + 40_000, END, MeasurementStatus::Pending)
                    },
                ],
            },
            ReceiptMetric {
                metric_code: "cma.sandbox.ram.working_set_gib_seconds".into(),
                unit: "byte_milliseconds".into(),
                coverage: MetricCoverage {
                    expected_ms: 60_000,
                    measured_ms: 60_000,
                    ..Default::default()
                },
                measured_quantity: Some(memory.clone()),
                estimated_quantity: None,
                known_subtotal: Some(memory.clone()),
                complete_quantity: Some(memory.clone()),
                intervals: vec![ReceiptInterval {
                    measured_quantity: Some(memory),
                    allocation_cap: Some(quantity("12000000000000000", "1")),
                    derivation: Some(QuantityDerivation::LeftHold),
                    ..interval(START, END, MeasurementStatus::Measured)
                }],
            },
            ReceiptMetric {
                metric_code: "cma.sandbox.disk.pvc_used_gib_seconds".into(),
                unit: "byte_milliseconds".into(),
                coverage: MetricCoverage {
                    expected_ms: 60_000,
                    pending_ms: 60_000,
                    ..Default::default()
                },
                measured_quantity: None,
                estimated_quantity: None,
                known_subtotal: None,
                complete_quantity: None,
                intervals: vec![ReceiptInterval {
                    allocation_cap: Some(quantity("64424509440000", "1")),
                    reason: Some(CoverageReason::NoUsableVolumeSample),
                    ..interval(START, END, MeasurementStatus::Pending)
                }],
            },
        ],
    })
}
