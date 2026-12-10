use super::*;
use crate::alv2::{
    evidence::{
        sample_for_case,
        source::{measurement_claim, ClockCalibration},
        tests::{artifact, clock, id, manifest, ns, stamp, witness},
        EvidenceBundle,
    },
    types::{
        CaseClass, Event, Execution, Fact, FactItem, FactValue, MeasureUnit, PreflightStatus, Row,
        Subject, SubjectObservation, SubjectRole,
    },
};
use serde_json::json;

#[derive(Clone, Copy)]
enum Mutation {
    None,
    BoundaryGap,
    Reset,
    ContradictoryValue,
}

fn write_json(root: &Path, mut reference: Artifact, value: &impl serde::Serialize) -> Artifact {
    let bytes = serde_json::to_vec(value).unwrap();
    std::fs::write(root.join(&reference.path), &bytes).unwrap();
    reference.sha256 = digest(&bytes);
    reference
}

fn imported_counter(mutation: Mutation) -> Checked<CounterDelta> {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::create_dir(root.join("artifacts")).unwrap();
    let mut manifest = manifest();
    manifest.preflight.status = PreflightStatus::Blocked;
    manifest.cases[0].row_id = Row::Row822;
    manifest.cases[0].variant = id("mixed_50");
    manifest.cases[0].population = id("mixed_50");
    manifest.cases[0].class = CaseClass::Workload;
    manifest
        .clocks
        .push(clock("metrics", Source::ServiceMetrics));
    for index in 0..manifest.clocks.len() {
        let clock = &manifest.clocks[index];
        let calibration = ClockCalibration::for_clock(
            &manifest,
            clock,
            clock.calibration_ref.locator.clone().unwrap(),
        );
        manifest.clocks[index].calibration_ref =
            write_json(root, clock.calibration_ref.clone(), &calibration);
    }
    // The shared reader checks each declared file digest even in a diagnostic
    // whose candidate preflight is blocked.
    fn write_placeholders(root: &Path, value: &serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(path) = map.get("path").and_then(serde_json::Value::as_str) {
                    let path = root.join(path);
                    if !path.exists() {
                        std::fs::write(&path, path.file_stem().unwrap().to_str().unwrap()).unwrap();
                    }
                }
                for child in map.values() {
                    write_placeholders(root, child);
                }
            }
            serde_json::Value::Array(values) => {
                for child in values {
                    write_placeholders(root, child);
                }
            }
            _ => {}
        }
    }
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    write_placeholders(root, &serde_json::to_value(&manifest).unwrap());
    std::fs::write(root.join("manifest.json"), &manifest_bytes).unwrap();
    let start = stamp(
        "runner",
        "2026-01-01T00:00:02Z",
        Some(2_000_000_000),
        1_000_000,
    );
    let end = stamp(
        "runner",
        "2026-01-01T00:00:12Z",
        Some(12_000_000_000),
        1_000_000,
    );
    let mut sample = sample_for_case(
        &manifest,
        &digest(&manifest_bytes),
        &manifest.cases[0],
        id("metric-sample"),
        &start,
        Execution::Completed,
        id("complete"),
    )
    .unwrap();
    sample.subjects.push(Subject {
        subject_ref: id("metric-process"),
        role: SubjectRole::Control,
        owner_ref: id("owner"),
        resource_ref: id("process-0"),
        operation_ref: None,
        parent_ref: None,
        original_request_sha256: None,
    });
    let scope = ObservationScope::for_sample(&manifest, &sample, sample.subjects.clone());
    let mut runner = witness("runner", Source::Runner);
    runner.at = end.clone();
    runner.artifact = artifact("workload-window");
    let mut window = Measure {
        value: ns(10_000_000_000),
        unit: MeasureUnit::Ns,
        start: Event {
            at: start,
            witness: runner.clone(),
        },
        end: Event {
            at: end.clone(),
            witness: runner.clone(),
        },
        witness: runner.clone(),
    };
    let reference = write_json(
        root,
        runner.artifact,
        &SourceRecord {
            locator: id("workload-window"),
            scope: scope.clone(),
            source: Source::Runner,
            source_ref: id("runner"),
            observed_at: end,
            claims: BTreeMap::from([
                (
                    "event:start".to_owned(),
                    json!({"event_at": window.start.at}),
                ),
                ("event:end".to_owned(), json!({"event_at": window.end.at})),
                ("measure:window".to_owned(), measurement_claim(&window)),
            ]),
        },
    );
    window.witness.artifact = reference.clone();
    window.start.witness.artifact = reference.clone();
    window.end.witness.artifact = reference;
    sample.measurements.insert("window".to_owned(), window);
    let mut series = Vec::new();
    for (seconds, value) in [(1, 10), (3, 10), (6, 12), (9, 15), (11, 19), (13, 19)] {
        if seconds == 3 && matches!(mutation, Mutation::BoundaryGap) {
            continue;
        }
        let metric_at = stamp(
            "metrics",
            &format!("2026-01-01T00:00:{seconds:02}Z"),
            Some(seconds * 1_000_000_000),
            1_000_000,
        );
        let value = if seconds == 9 && matches!(mutation, Mutation::Reset) {
            1
        } else {
            value
        };
        let mut claim = json!({
            "metric": "cma_relay_poke_attempts_total", "unit": "count",
            "series_ref": "relay", "replica_ref": "replica-0", "process_ref": "process-0",
            "labels": {}, "value": value.to_string(),
        });
        let locator = format!("reading-{seconds}");
        let reference = write_json(
            root,
            artifact(&locator),
            &SourceRecord {
                locator: id(&locator),
                scope: scope.clone(),
                source: Source::ServiceMetrics,
                source_ref: id("metrics"),
                observed_at: metric_at.clone(),
                claims: BTreeMap::from([("metric".to_owned(), claim.clone())]),
            },
        );
        if seconds == 9 && matches!(mutation, Mutation::ContradictoryValue) {
            claim["value"] = json!("16");
        }
        claim["source_ref"] = json!("metrics");
        claim["at"] = json!(metric_at);
        claim["artifact"] = json!(&reference);
        sample.raw_refs.push(reference);
        series.push(claim);
    }
    let inventory = FactValue::Array(
        sample
            .raw_refs
            .iter()
            .map(|artifact| FactItem::Id(artifact.locator.clone().unwrap()))
            .collect(),
    );
    let mut inventory_witness = witness("metrics", Source::ServiceMetrics);
    inventory_witness.at = stamp(
        "metrics",
        "2026-01-01T00:00:13Z",
        Some(13_000_000_000),
        1_000_000,
    );
    inventory_witness.artifact = write_json(
        root,
        artifact("query-inventory"),
        &SourceRecord {
            locator: id("query-inventory"),
            scope,
            source: inventory_witness.source,
            source_ref: inventory_witness.source_ref.clone(),
            observed_at: inventory_witness.at.clone(),
            claims: BTreeMap::from([("fact:metric_reading_ids".to_owned(), json!(inventory))]),
        },
    );
    sample.subject_observations.push(SubjectObservation {
        subject_ref: id("metric-process"),
        events: BTreeMap::new(),
        measurements: BTreeMap::new(),
        facts: BTreeMap::from([(
            "metric_reading_ids".to_owned(),
            Fact {
                value: inventory,
                witness: inventory_witness,
            },
        )]),
    });
    let metric = write_json(
        root,
        artifact("series"),
        &json!({
            "schema_version": sample.schema_version, "run_id": sample.run_id,
            "sample_id": sample.sample_id, "series": series,
        }),
    );
    sample.metric_refs.push(metric);
    let mut bytes = serde_json::to_vec(&sample).unwrap();
    bytes.push(b'\n');
    std::fs::write(root.join("samples.jsonl"), bytes).unwrap();
    std::fs::write(root.join("faults.jsonl"), []).unwrap();
    std::fs::write(root.join("reconcile.jsonl"), []).unwrap();
    let bundle = EvidenceBundle::read(root).unwrap();
    let sample = &bundle.samples[0];
    let series = read_metric_series(
        root,
        &bundle.manifest,
        sample,
        &sample.measurements["window"],
        &bundle.manifest.clocks,
        3_000_000_000,
    )?;
    series[0].delta()
}

#[test]
fn imported_counter_brackets_uncertain_clocks_and_checks_raw_readings() {
    assert_eq!(
        imported_counter(Mutation::None),
        Ok(CounterDelta { lower: 9, upper: 9 })
    );
    assert_eq!(
        imported_counter(Mutation::BoundaryGap),
        Err(CheckError::Blocked("metric_observation_gap"))
    );
    assert_eq!(
        imported_counter(Mutation::Reset),
        Err(CheckError::Blocked(
            "counter_reset_or_inconsistent_incarnation"
        ))
    );
    assert_eq!(
        imported_counter(Mutation::ContradictoryValue),
        Err(CheckError::Failed("metric_reading_disagrees_with_source"))
    );
}

#[test]
fn exact_values_preserve_nanoseconds_and_reject_lossy_precision() {
    assert_eq!(
        exact_value("54.000000001", Unit::Seconds),
        Ok(54_000_000_001)
    );
    assert_eq!(
        exact_value("9007199254740993", Unit::Count),
        Ok(9_007_199_254_740_993)
    );
    assert_eq!(
        exact_value("1.0", Unit::Bytes),
        Err(CheckError::Failed("invalid_exact_metric_value"))
    );
    assert_eq!(
        exact_value("1.0000000001", Unit::Seconds),
        Err(CheckError::Failed("invalid_exact_metric_value"))
    );
}
