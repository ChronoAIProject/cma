use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

use serde::Deserialize;

use super::super::{
    evidence::{artifact_path, decode, digest, verify_artifact, Error},
    types::{Artifact, Clock, Id, Sample, SchemaVersion, Source, Stamp},
};
use super::{
    metrics::{Point, Series},
    present, require, CheckError, Checked, Process,
};

const MAX_ARTIFACT_BYTES: usize = 256 * 1024 * 1024;
const LABELS: &[&str] = &[
    "class",
    "kind",
    "method",
    "operation",
    "outcome",
    "phase",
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

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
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
    points: Vec<Point>,
}

impl MetricSeries {
    pub(crate) fn series(&self) -> Series<'_> {
        Series {
            process: Process {
                replica: self.replica.as_str(),
                incarnation: self.process.as_str(),
            },
            points: &self.points,
        }
    }
}

/// Read the sample's individually stamped metric records from verified bytes.
/// The supplied start stamp comes from that sample's verified window measure.
pub(crate) fn read_metric_series(
    root: &Path,
    sample: &Sample,
    start: &Stamp,
    clocks: &[Clock],
) -> Checked<Vec<MetricSeries>> {
    if sample.metric_refs.is_empty() {
        return Err(CheckError::Blocked("workload_metric_artifacts"));
    }
    let mut grouped = BTreeMap::new();
    let mut raw_artifacts = BTreeSet::new();
    for reference in &sample.metric_refs {
        let path = artifact_path(root, reference).map_err(artifact_error)?;
        let bytes = crate::config::bounded_read(&path, MAX_ARTIFACT_BYTES)
            .map_err(|error| artifact_error(error.into()))?;
        require(digest(&bytes) == reference.sha256, "metric_artifact_digest")?;
        let artifact: MetricArtifact = decode(&bytes).map_err(artifact_error)?;
        require(
            artifact.schema_version == sample.schema_version
                && artifact.run_id == sample.run_id
                && artifact.sample_id == sample.sample_id,
            "metric_artifact_scope",
        )?;
        for reading in artifact.series {
            require(
                reading.artifact.locator.is_some()
                    && reading
                        .labels
                        .keys()
                        .all(|label| LABELS.contains(&label.as_str())),
                "metric_artifact_locator_or_labels",
            )?;
            if raw_artifacts.insert((
                reading.artifact.path.clone(),
                reading.artifact.sha256.clone(),
            )) {
                verify_artifact(root, &reading.artifact).map_err(artifact_error)?;
            }
            record(&mut grouped, reading, start, clocks)?;
        }
    }
    if grouped.is_empty() {
        return Err(CheckError::Blocked("empty_workload_metric_artifact"));
    }
    Ok(grouped.into_values().collect())
}

fn record(
    grouped: &mut BTreeMap<(Id, Id), MetricSeries>,
    reading: Reading,
    start: &Stamp,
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
        ) && clock.incarnation_ref == reading.source_ref,
        "metric_source_clock",
    )?;
    let bounds = super::imported::elapsed_between(start, &reading.at, clocks)?;
    if bounds.lower_ns != bounds.upper_ns {
        return Err(CheckError::Blocked("uncertain_metric_window_offset"));
    }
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
            points: Vec::new(),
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
    series.points.push(Point {
        time_ns: bounds.lower_ns,
        value,
    });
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
mod tests {
    use super::*;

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
