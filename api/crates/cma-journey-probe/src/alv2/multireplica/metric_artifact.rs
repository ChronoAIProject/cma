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

mod window;
use window::GaugeWindow;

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
mod tests;
