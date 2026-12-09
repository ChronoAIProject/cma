//! F55/F56: two producer serializations of the same logical 8.1-4 admission
//! evidence, each read back from disk through the strict bundle reader.
//!
//! The operator profile emulates the Python `EvidenceBundle` adaptation: reversed
//! object key order, different whitespace, reversed JSONL record order, its own
//! producer reference and the display-only `elapsed_ms`/`ok` projections.

use super::{fixture, p95_vector, verdict};
use crate::alv2::{
    evidence::{
        self,
        source::{measurement_claim, ClockCalibration, ObservationScope, SourceRecord},
        EvidenceBundle, EvidenceSink,
    },
    gate::{checksums, report},
    types::{
        CaseClass, Event, Execution, Manifest, Measure, MeasureUnit, OperationResult, PlanCase,
        PreflightStatus, Purpose, Report, Row, Sample, Sha, Source, Verdict, Witness,
    },
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Producer {
    Rust,
    Operator,
}

const SECOND: u128 = 1_000_000_000;

fn plan(producer: Producer, count: usize) -> Manifest {
    let mut manifest = fixture::manifest();
    manifest.purpose = Purpose::RowDiagnostic;
    manifest.preflight.status = PreflightStatus::Blocked;
    manifest.producer_ref = fixture::id(match producer {
        Producer::Rust => "rust-writer",
        Producer::Operator => "operator-evidence-bundle",
    });
    manifest.cases = (1..=count)
        .map(|ordinal| PlanCase {
            case_id: fixture::id(&format!("case-8.1-4-turn_admit-{ordinal}")),
            row_id: Row::Row814,
            variant: fixture::id("turn_admit"),
            population: fixture::id("turn_admit"),
            class: CaseClass::Sla,
            fixture_id: fixture::id("fixture"),
            ordinal: fixture::uint(ordinal as u64),
            max_observation_ns: fixture::ns(400_000_000_000),
            expected_fault_kinds: vec![],
            scenario_offset_tolerance_ns: fixture::ns(1),
            max_observation_gap_ns: fixture::ns(1),
        })
        .collect();
    manifest
}

/// Write the manifest's supporting artifacts and clock calibration.
fn supporting(source: &Path, manifest: &mut Manifest) {
    fs::create_dir_all(source.join("artifacts")).unwrap();
    let clock = &manifest.clocks[0];
    let calibration = ClockCalibration::for_clock(
        manifest,
        clock,
        clock.calibration_ref.locator.clone().unwrap(),
    );
    let bytes = serde_json::to_vec(&calibration).unwrap();
    fs::write(source.join(&clock.calibration_ref.path), &bytes).unwrap();
    manifest.clocks[0].calibration_ref.sha256 = evidence::digest(&bytes);
    let artifacts = manifest
        .images
        .iter()
        .map(|image| &image.witness)
        .chain(manifest.replicas.iter().map(|replica| &replica.build_ref))
        .chain(
            manifest
                .fixtures
                .iter()
                .map(|fixture| &fixture.manifest_ref),
        )
        .chain([
            &manifest.operator_authorization_ref,
            &manifest.wave_approval_ref,
            &manifest.preflight.migration_ref,
            &manifest.preflight.operator_status_ref,
            &manifest.preflight.fixture_capacity_ref,
            &manifest.policy.cpu_basis_approval,
            &manifest.policy.memory_policy_approval,
            &manifest.policy.cas_conflict_policy_ref,
        ])
        .chain(&manifest.policy.deadline_interpretation_ref);
    for artifact in artifacts {
        let path = source.join(&artifact.path);
        fs::write(&path, path.file_stem().unwrap().to_str().unwrap()).unwrap();
    }
}

fn utc(nanos: u128) -> String {
    let seconds = nanos / SECOND;
    format!(
        "2026-01-01T{:02}:{:02}:{:02}.{:09}Z",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        nanos % SECOND
    )
}

fn bind(
    directory: &Path,
    scope: &ObservationScope,
    witness: &mut Witness,
    claims: BTreeMap<String, Value>,
) {
    let record = SourceRecord {
        locator: witness.artifact.locator.clone().unwrap(),
        scope: scope.clone(),
        source: witness.source,
        source_ref: witness.source_ref.clone(),
        observed_at: witness.at.clone(),
        claims,
    };
    let bytes = serde_json::to_vec(&record).unwrap();
    fs::write(directory.join(&witness.artifact.path), &bytes).unwrap();
    witness.artifact.sha256 = evidence::digest(&bytes);
}

/// One admission sample whose measurement recomputes from its own stamps.
fn admission(
    directory: &Path,
    manifest: &Manifest,
    sha: &Sha,
    case: &PlanCase,
    elapsed: u128,
) -> Sample {
    let start = case.ordinal.get() as u128 * SECOND;
    let clock = &manifest.clocks[0];
    let stamp = |at: u128| fixture::stamp(clock.id.as_str(), &utc(at), Some(at), 1);
    let mut sample = evidence::sample_for_case(
        manifest,
        sha,
        case,
        fixture::id(&format!("sample-{}", case.case_id)),
        &stamp(start),
        Execution::Completed,
        fixture::id("observed"),
    )
    .unwrap();
    sample.elapsed_ms = Some((elapsed / 1_000) as f64 / 1_000.0);
    sample.ok = true;
    let scope = ObservationScope::for_sample(manifest, &sample, sample.subjects.clone());
    let witness = |label: &str, at: u128| Witness {
        source: Source::Runner,
        source_ref: clock.incarnation_ref.clone(),
        at: stamp(at),
        artifact: fixture::artifact(&format!("{}-{label}", sample.sample_id)),
    };
    for (name, at) in [("dispatch", start), ("durable_admitted", start + elapsed)] {
        let mut witness = witness(name, at);
        let at = witness.at.clone();
        bind(
            directory,
            &scope,
            &mut witness,
            BTreeMap::from([(format!("event:{name}"), json!({"event_at": at}))]),
        );
        sample.events.insert(name.into(), Event { at, witness });
    }
    let mut measure = Measure {
        value: fixture::ns(elapsed),
        unit: MeasureUnit::Ns,
        start: sample.events["dispatch"].clone(),
        end: sample.events["durable_admitted"].clone(),
        witness: witness("measure-e2e", start + elapsed),
    };
    let claim = measurement_claim(&measure);
    bind(
        directory,
        &scope,
        &mut measure.witness,
        BTreeMap::from([("measure:e2e".into(), claim)]),
    );
    sample.measurements.insert("e2e".into(), measure);
    sample
}

/// Serialize with reversed key order and spaced separators, one line per value.
fn operator_json(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().rev().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                out.push_str(&serde_json::to_string(key).unwrap());
                out.push_str(": ");
                operator_json(item, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                operator_json(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&serde_json::to_string(scalar).unwrap()),
    }
}

fn produce(root: &Path, producer: Producer, values: &[u128]) -> (Report, Vec<u8>) {
    let source = root.join(format!("{producer:?}-source"));
    let directory = root.join(format!("{producer:?}-bundle"));
    let mut manifest = plan(producer, values.len());
    supporting(&source, &mut manifest);
    let bytes = match producer {
        Producer::Rust => {
            let mut bytes = serde_json::to_vec(&manifest).unwrap();
            bytes.push(b'\n');
            bytes
        }
        Producer::Operator => {
            let mut text = String::new();
            operator_json(&serde_json::to_value(&manifest).unwrap(), &mut text);
            format!("{text}\n\n").into_bytes()
        }
    };
    let sink = EvidenceSink::create_from_manifest_bytes(&directory, &bytes).unwrap();
    sink.import_manifest_artifacts(&source).unwrap();
    let sha = sink.manifest_sha256().clone();
    fs::create_dir_all(directory.join("artifacts")).unwrap();
    for (case, &elapsed) in manifest.cases.iter().zip(values) {
        let sample = admission(sink.directory(), &manifest, &sha, case, elapsed);
        sink.append(&OperationResult {
            sample,
            faults: vec![],
            reconciliation: vec![],
        })
        .unwrap();
    }
    sink.finish().unwrap();
    if producer == Producer::Operator {
        let path = directory.join("samples.jsonl");
        let text = fs::read_to_string(&path).unwrap();
        let mut lines = String::new();
        for line in text.lines().rev() {
            operator_json(&serde_json::from_str(line).unwrap(), &mut lines);
            lines.push('\n');
        }
        fs::write(path, lines).unwrap();
    }
    checksums::write(&directory).unwrap();
    checksums::verify(&directory).unwrap();
    let bundle = EvidenceBundle::read(&directory).unwrap();
    (report::compute(&directory, &bundle).unwrap(), bytes)
}

/// Producer-neutral projection: artifact digests differ with each producer's
/// manifest bytes, while every semantic value and reference must agree.
fn normalized(report: &Report) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("sha256");
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut rows = serde_json::to_value(&report.rows).unwrap();
    strip(&mut rows);
    json!({"rows": rows, "global_verdict": report.global_verdict, "coverage": report.coverage})
}

fn compare(values: &[u128]) -> [Report; 2] {
    let root = tempfile::tempdir().unwrap();
    let (rust, rust_manifest) = produce(root.path(), Producer::Rust, values);
    let (operator, operator_manifest) = produce(root.path(), Producer::Operator, values);
    assert_ne!(rust_manifest, operator_manifest);
    assert_ne!(rust.manifest_sha256, operator.manifest_sha256);
    assert_ne!(rust.input_digests, operator.input_digests);
    assert_eq!(normalized(&rust), normalized(&operator));
    [rust, operator]
}

fn admission_stats(report: &Report) -> &crate::alv2::types::Stats {
    let row = report
        .rows
        .iter()
        .find(|row| row.row_id == Row::Row814)
        .unwrap();
    row.populations
        .iter()
        .find(|stats| stats.population.as_str() == "turn_admit" && stats.metric.as_str() == "e2e")
        .unwrap()
}

#[test]
fn f55_operator_and_rust_producers_compute_the_same_admission_report() {
    for report in compare(&p95_vector(20_000_000, 40_000_000, 41_000_000)) {
        let stats = admission_stats(&report);
        assert_eq!(stats.n.get(), 100);
        assert_eq!(stats.p50_ns.unwrap().get(), 20_000_000);
        assert_eq!(stats.p95_ns.unwrap().get(), 40_000_000);
        assert_eq!(stats.max_ns.unwrap().get(), 41_000_000);
        assert_eq!(verdict(stats, "p95"), Verdict::Pass);
        // A diagnostic bundle can never authorize the release gate.
        assert_ne!(report.global_verdict, Verdict::Pass);
    }
}

#[test]
fn f56_operator_ok_and_display_rounding_cannot_hide_a_p95_miss() {
    for report in compare(&p95_vector(20_000_000, 40_000_001, 41_000_000)) {
        let stats = admission_stats(&report);
        assert_eq!(stats.p95_ns.unwrap().get(), 40_000_001);
        assert_eq!(stats.p95_ms, Some(40.0));
        assert_eq!(verdict(stats, "p95"), Verdict::Fail);
        let row = report
            .rows
            .iter()
            .find(|row| row.row_id == Row::Row814)
            .unwrap();
        assert_eq!(row.verdict, Verdict::Fail);
        assert_eq!(report.global_verdict, Verdict::Fail);
    }
}
