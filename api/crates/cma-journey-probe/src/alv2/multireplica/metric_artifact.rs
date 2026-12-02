use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

use serde::Deserialize;

use super::super::{
    evidence::source::{ObservationScope, SourceRecord},
    evidence::{artifact_path, decode, digest, sample_latency, Error},
    types::{Artifact, Clock, Id, Manifest, Measure, Sample, SchemaVersion, Source, Stamp},
};
use super::{metrics::Point, present, require, CheckError, Checked, Process};

const MAX_ARTIFACT_BYTES: usize = 256 * 1024 * 1024;
const LABELS: &[&str] = &[
    "class",
    "kind",
    "method",
    "operation",
    "outcome",
    "phase",
    "result",
    "route",
    "status",
    "worker",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetricArtifact {
    schema_version: SchemaVersion,
    run_id: Id,
    sample_id: Id,
    series: Vec<Reading>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reading {
    metric: Id,
    unit: Unit,
    series_ref: Id,
    source_ref: Id,
    replica_ref: Id,
    process_ref: Id,
    at: Stamp,
    labels: BTreeMap<String, Id>,
    value: String,
    artifact: Artifact,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Unit {
    Count,
    Bytes,
    Seconds,
    Ns,
}

pub(crate) struct MetricSeries {
    pub(crate) metric: Id,
    pub(crate) labels: BTreeMap<String, Id>,
    pub(crate) unit: Unit,
    replica: Id,
    process: Id,
    source: Id,
    clock: Id,
    gauge: Option<GaugeWindow>,
    observations: Vec<(Stamp, u64)>,
    delta: Option<CounterDelta>,
}

impl MetricSeries {
    pub(super) fn process(&self) -> Process<'_> {
        Process {
            replica: self.replica.as_str(),
            incarnation: self.process.as_str(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct CounterDelta {
    pub(super) lower: u64,
    pub(super) upper: u64,
}

impl CounterDelta {
    pub(super) fn contains(self, value: u64) -> bool {
        (self.lower..=self.upper).contains(&value)
    }

    pub(super) fn add(self, other: Self) -> Checked<Self> {
        Ok(Self {
            lower: present(
                self.lower.checked_add(other.lower),
                "metric_counter_overflow",
            )?,
            upper: present(
                self.upper.checked_add(other.upper),
                "metric_counter_overflow",
            )?,
        })
    }
}

impl MetricSeries {
    pub(super) fn delta(&self) -> Checked<CounterDelta> {
        present(self.delta, "metric_counter_required")
    }
}

pub(super) fn read_metric_series(
    root: &Path,
    manifest: &Manifest,
    sample: &Sample,
    window: &Measure,
    clocks: &[Clock],
    max_gap_ns: u64,
) -> Checked<Vec<MetricSeries>> {
    if sample.metric_refs.is_empty() {
        return Err(CheckError::Blocked("workload_metric_artifacts"));
    }
    let mut grouped = BTreeMap::new();
    let mut records = BTreeMap::new();
    let mut calibrated = BTreeSet::new();
    let mut observed_readings = BTreeSet::new();
    let mut expected_readings = BTreeSet::new();
    for subject in &sample.subjects {
        let Some(observation) = sample
            .subject_observations
            .iter()
            .find(|entry| entry.subject_ref == subject.subject_ref)
        else {
            continue;
        };
        if observation.facts.contains_key("metric_reading_ids") {
            let inventory = super::recorded::fact(
                &observation.facts,
                "metric_reading_ids",
                &[
                    Source::Operator,
                    Source::K8sOperator,
                    Source::ServiceMetrics,
                ],
            )?;
            for locator in super::recorded::ids(inventory)? {
                expected_readings.insert((subject.resource_ref.as_str(), locator));
            }
        }
    }
    let declared_sources: DeclaredSources<'_> = sample
        .raw_refs
        .iter()
        .filter_map(|artifact| {
            Some((
                artifact.path.as_str(),
                &artifact.sha256,
                artifact.locator.as_ref()?,
            ))
        })
        .collect();
    for reference in &sample.metric_refs {
        let artifact: MetricArtifact =
            decode(&read_bytes(root, reference)?).map_err(artifact_error)?;
        require(
            artifact.schema_version == sample.schema_version
                && artifact.run_id == sample.run_id
                && artifact.sample_id == sample.sample_id,
            "metric_artifact_scope",
        )?;
        for reading in artifact.series {
            let mut subjects = sample.subjects.iter().filter(|subject| {
                subject.resource_ref == reading.process_ref
                    && subject.role == super::super::types::SubjectRole::Control
            });
            let subject = present(subjects.next(), "missing_metric_process_subject")?;
            require(
                subjects.next().is_none(),
                "duplicate_metric_process_subject",
            )?;
            let locator = present(
                reading.artifact.locator.as_ref(),
                "missing_metric_source_locator",
            )?;
            require(
                observed_readings.insert((reading.process_ref.clone(), locator.clone())),
                "duplicate_metric_reading",
            )?;
            let scope = ObservationScope::for_sample(manifest, sample, vec![subject.clone()]);
            let clock = present(
                clocks.iter().find(|clock| clock.id == reading.at.clock_id),
                "missing_metric_clock",
            )?;
            verify_reading(
                root,
                &scope,
                &declared_sources,
                &mut records,
                &reading,
                clock.source,
            )?;
            let calibration = &clock.calibration_ref;
            if calibrated.insert(&clock.id) {
                let locator =
                    present(calibration.locator.as_ref(), "missing_metric_clock_locator")?;
                let observed: super::super::evidence::source::ClockCalibration =
                    decode(&read_bytes(root, calibration)?).map_err(artifact_error)?;
                let expected = super::super::evidence::source::ClockCalibration::for_clock(
                    manifest,
                    clock,
                    locator.clone(),
                );
                require(
                    observed == expected,
                    "metric_clock_calibration_disagreement",
                )?;
            }
            record(&mut grouped, reading, clocks)?;
        }
    }
    if grouped.is_empty() {
        return Err(CheckError::Blocked("empty_workload_metric_artifact"));
    }
    let observed: BTreeSet<_> = observed_readings
        .iter()
        .map(|(process, locator)| (process.as_str(), locator.as_str()))
        .collect();
    if expected_readings.is_empty() || !expected_readings.is_subset(&observed) {
        return Err(CheckError::Blocked("incomplete_metric_query_inventory"));
    }
    require(
        observed == expected_readings,
        "unexpected_metric_query_reading",
    )?;
    grouped
        .into_values()
        .map(|mut series| {
            series.check_window(window, clocks, max_gap_ns)?;
            Ok(series)
        })
        .collect()
}

fn read_bytes(root: &Path, artifact: &Artifact) -> Checked<Vec<u8>> {
    let path = artifact_path(root, artifact).map_err(artifact_error)?;
    let bytes = crate::config::bounded_read(&path, MAX_ARTIFACT_BYTES)
        .map_err(|error| artifact_error(error.into()))?;
    require(digest(&bytes) == artifact.sha256, "metric_artifact_digest")?;
    Ok(bytes)
}

type SourceRecords = BTreeMap<String, (super::super::types::Sha, BTreeMap<Id, SourceRecord>)>;
type DeclaredSources<'a> = BTreeSet<(&'a str, &'a super::super::types::Sha, &'a Id)>;

fn verify_reading(
    root: &Path,
    scope: &ObservationScope,
    declared_sources: &DeclaredSources<'_>,
    records: &mut SourceRecords,
    reading: &Reading,
    clock_source: Source,
) -> Checked<()> {
    let locator = present(
        reading.artifact.locator.as_ref(),
        "missing_metric_source_locator",
    )?;
    require(
        declared_sources.contains(&(
            reading.artifact.path.as_str(),
            &reading.artifact.sha256,
            locator,
        )),
        "undeclared_metric_source_artifact",
    )?;
    if !records.contains_key(&reading.artifact.path) {
        let bytes = read_bytes(root, &reading.artifact)?;
        let source: Vec<SourceRecord> = if let Ok(record) = decode::<SourceRecord>(&bytes) {
            vec![record]
        } else if let Ok(items) = decode::<Vec<SourceRecord>>(&bytes) {
            items
        } else {
            bytes
                .split(|byte| *byte == b'\n')
                .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
                .map(|line| decode(line).map_err(artifact_error))
                .collect::<Checked<_>>()?
        };
        let mut by_locator = BTreeMap::new();
        for record in source {
            require(
                by_locator.insert(record.locator.clone(), record).is_none(),
                "duplicate_metric_locator",
            )?;
        }
        records.insert(
            reading.artifact.path.clone(),
            (reading.artifact.sha256.clone(), by_locator),
        );
    }
    let (hash, raw) = &records[&reading.artifact.path];
    let raw = present(raw.get(locator), "unresolved_metric_source_locator")?;
    let claim = serde_json::json!({
        "metric": reading.metric, "unit": reading.unit, "series_ref": reading.series_ref,
        "replica_ref": reading.replica_ref, "process_ref": reading.process_ref,
        "labels": reading.labels, "value": reading.value,
    });
    require(
        *hash == reading.artifact.sha256
            && raw.scope == *scope
            && matches!(
                raw.source,
                Source::ServiceMetrics | Source::K8sOperator | Source::Operator
            )
            && raw.source == clock_source
            && raw.source_ref == reading.source_ref
            && raw.observed_at == reading.at
            && raw.claims.get("metric") == Some(&claim),
        "metric_reading_disagrees_with_source",
    )
}

fn record(
    grouped: &mut BTreeMap<(Id, Id), MetricSeries>,
    reading: Reading,
    clocks: &[Clock],
) -> Checked<()> {
    let clock = present(
        clocks.iter().find(|clock| clock.id == reading.at.clock_id),
        "missing_metric_clock",
    )?;
    require(
        matches!(
            clock.source,
            Source::ServiceMetrics | Source::K8sOperator | Source::Operator
        ) && clock.incarnation_ref == reading.source_ref
            && reading
                .labels
                .keys()
                .all(|label| LABELS.contains(&label.as_str())),
        "metric_source_clock_or_labels",
    )?;
    let value = exact_value(&reading.value, reading.unit)?;
    let series = grouped
        .entry((reading.series_ref, reading.process_ref.clone()))
        .or_insert_with(|| MetricSeries {
            metric: reading.metric.clone(),
            labels: reading.labels.clone(),
            unit: reading.unit,
            replica: reading.replica_ref.clone(),
            process: reading.process_ref,
            source: reading.source_ref.clone(),
            clock: reading.at.clock_id.clone(),
            gauge: None,
            observations: Vec::new(),
            delta: None,
        });
    require(
        series.metric == reading.metric
            && series.labels == reading.labels
            && series.unit == reading.unit
            && series.replica == reading.replica_ref
            && series.source == reading.source_ref
            && series.clock == reading.at.clock_id,
        "metric_series_identity_changed",
    )?;
    series.observations.push((reading.at, value));
    Ok(())
}

struct GaugeWindow {
    from: usize,
    through: usize,
    always_inside: std::ops::RangeInclusive<usize>,
    duration: u64,
    end_offset: super::super::evidence::Elapsed,
    first_offset: super::super::evidence::Elapsed,
    origin: Stamp,
}

impl GaugeWindow {
    fn bounds(&self) -> super::idle::GaugeBounds {
        super::idle::GaugeBounds {
            start_lower: -self.first_offset.upper_ns,
            start_upper: -self.first_offset.lower_ns,
            end_lower: self.end_offset.lower_ns - self.first_offset.upper_ns,
            end_upper: self.end_offset.upper_ns - self.first_offset.lower_ns,
            duration: self.duration,
        }
    }
}

impl MetricSeries {
    fn check_window(&mut self, window: &Measure, clocks: &[Clock], max_gap_ns: u64) -> Checked<()> {
        let samples = &self.observations;
        let start = &window.start.at;
        let end = &window.end.at;
        for pair in samples.windows(2) {
            let local = latency(&pair[0].0, &pair[1].0, clocks)?;
            require(local.upper_ns > 0, "nonmonotonic_metric_stamps")?;
            if local.lower_ns <= 0 {
                return Err(CheckError::Blocked("metric_observation_gap"));
            }
        }
        let before_start = self.before(start, clocks)?;
        let after_start = self.after(start, clocks)?;
        let before_end = self.before(end, clocks)?;
        let after_end = self.after(end, clocks)?;
        if after_start > before_end {
            return Err(CheckError::Blocked("metric_window_incomplete"));
        }
        let gauge = matches!(
            self.metric.as_str(),
            "cma_process_rss_bytes" | "container_memory_working_set_bytes"
        );
        for pair in samples[before_start..=after_end].windows(2) {
            let gap = latency(&pair[0].0, &pair[1].0, clocks)?;
            require(gap.upper_ns > 0, "nonmonotonic_metric_stamps")?;
            if gap.lower_ns <= 0 || gap.upper_ns > i128::from(max_gap_ns) {
                return Err(CheckError::Blocked("metric_observation_gap"));
            }
            if !gauge && pair[0].1 > pair[1].1 {
                return Err(CheckError::Blocked(
                    "counter_reset_or_inconsistent_incarnation",
                ));
            }
        }
        if !gauge {
            self.delta = Some(CounterDelta {
                lower: samples[before_end].1 - samples[after_start].1,
                upper: samples[after_end].1 - samples[before_start].1,
            });
            return Ok(());
        }
        self.gauge = Some(GaugeWindow {
            from: before_start,
            through: after_end,
            always_inside: after_start..=before_end,
            duration: u64::try_from(window.value.get())
                .map_err(|_| CheckError::Failed("invalid_metric_window_duration"))?,
            end_offset: latency(start, end, clocks)?,
            first_offset: latency(start, &samples[before_start].0, clocks)?,
            origin: samples[before_start].0.clone(),
        });
        Ok(())
    }

    pub(super) fn validate_memory(&self, policy: super::idle::MemoryPolicy) -> Checked<()> {
        let window = present(self.gauge.as_ref(), "required_memory_gauge")?;
        let mut points = Vec::new();
        let origin_ticks = present(
            window.origin.mono_ns,
            "missing_metric_source_monotonic_time",
        )?
        .get();
        for (stamp, value) in &self.observations[window.from..=window.through] {
            let ticks = present(stamp.mono_ns, "missing_metric_source_monotonic_time")?.get();
            let time_ns = ticks
                .checked_sub(origin_ticks)
                .and_then(|ns| u64::try_from(ns).ok())
                .ok_or(CheckError::Failed("nonmonotonic_metric_stamps"))?;
            points.push(Point {
                time_ns,
                value: *value,
            });
        }
        let first = window.always_inside.start() - window.from;
        let last = window.always_inside.end() - window.from;
        super::idle::validate_bracketed_memory(&points, first..=last, window.bounds(), policy)
    }

    fn before(&self, boundary: &Stamp, clocks: &[Clock]) -> Checked<usize> {
        let mut covered = None;
        for (index, (stamp, _)) in self.observations.iter().enumerate() {
            if latency(stamp, boundary, clocks)?.lower_ns >= 0 {
                covered = Some(index);
            }
        }
        present(covered, "metric_window_start_or_end_uncovered")
    }

    fn after(&self, boundary: &Stamp, clocks: &[Clock]) -> Checked<usize> {
        for (index, (stamp, _)) in self.observations.iter().enumerate() {
            if latency(boundary, stamp, clocks)?.lower_ns >= 0 {
                return Ok(index);
            }
        }
        Err(CheckError::Blocked("metric_window_start_or_end_uncovered"))
    }
}

fn latency(
    start: &Stamp,
    end: &Stamp,
    clocks: &[Clock],
) -> Checked<super::super::evidence::Elapsed> {
    sample_latency(start, end, clocks).map_err(|error| match error {
        Error::Invalid("unknown clock") => CheckError::Blocked("missing_metric_clock"),
        _ => CheckError::Failed("invalid_metric_stamp"),
    })
}

/// Convert seconds to integer nanoseconds and preserve exact count/byte values.
fn exact_value(value: &str, unit: Unit) -> Checked<u64> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let precision = if unit == Unit::Seconds { 9 } else { 0 };
    require(
        !whole.is_empty()
            && (!fraction.is_empty() || !value.contains('.'))
            && whole.bytes().all(|byte| byte.is_ascii_digit())
            && fraction.bytes().all(|byte| byte.is_ascii_digit())
            && fraction.len() <= precision,
        "invalid_exact_metric_value",
    )?;
    let range_error = CheckError::Failed("metric_value_out_of_range");
    let whole: u64 = whole.parse().map_err(|_| range_error)?;
    if precision == 0 {
        return Ok(whole);
    }
    let fraction_ns = if fraction.is_empty() {
        0
    } else {
        fraction
            .parse::<u64>()
            .map_err(|_| CheckError::Failed("invalid_metric_fraction"))?
            * 10_u64.pow((precision - fraction.len()) as u32)
    };
    whole
        .checked_mul(super::SECOND)
        .and_then(|second_ns| second_ns.checked_add(fraction_ns))
        .ok_or(CheckError::Failed("metric_value_out_of_range"))
}

fn artifact_error(error: Error) -> CheckError {
    match error {
        Error::Io(io::ErrorKind::NotFound) => CheckError::Blocked("missing_metric_artifact"),
        _ => CheckError::Failed("invalid_metric_artifact"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alv2::{
        evidence::{
            sample_for_case,
            source::{measurement_claim, ClockCalibration},
            tests::{artifact, clock, id, manifest, ns, stamp, witness},
            EvidenceBundle,
        },
        types::{
            CaseClass, Event, Execution, Fact, FactItem, FactValue, MeasureUnit, PreflightStatus,
            Row, Subject, SubjectObservation, SubjectRole,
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
                            std::fs::write(&path, path.file_stem().unwrap().to_str().unwrap())
                                .unwrap();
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
}
