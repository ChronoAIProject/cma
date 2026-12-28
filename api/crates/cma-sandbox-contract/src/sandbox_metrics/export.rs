use super::{
    MetricsExportError, PhysicalSeries, RawPhysicalSeries, RawSample, ReportingExport, Sample,
    Selection, MAX_RESPONSE_BYTES, SOURCE_JOB,
};
use admission::{admit_row, export_window, ExportScope, RowFields};
use rendering::{render_selector, selector_pattern};
use reporting::{admit_strict, report_name, NameAction};
use samples::{admit_reading, compact_samples, raw_reading, ExportSample, SampleMode};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub mod admission;
pub mod rendering;
pub mod reporting;
pub mod samples;

type Result<T> = std::result::Result<T, MetricsExportError>;

// formal: core — Render the exact match pattern with fixed series and scope constraints. | selector rendering | Validated names supply the escaped pattern. JSON supplies the quoted pattern literal and the selected metric supplies the routing fields. | sandbox_metrics::export::rendering::render_selector
pub fn selector(selection: &Selection<'_>) -> Result<String> {
    selection.validate()?;
    let names = selector_pattern(selection.names);
    // JSON escaping also protects the regex backslash in the selector literal.
    let quoted_names = serde_json::to_string(&names).map_err(|_| invalid())?;
    Ok(render_selector(
        selection.metric.name(),
        selection.cluster,
        selection.namespace,
        selection.metric.metrics_path(),
        selection.metric.identity_label(),
        selection.metric.is_volume(),
        &quoted_names,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    metric: BTreeMap<String, String>,
    values: Vec<Option<f64>>,
    timestamps: Vec<u64>,
}

struct DecodedSeries {
    name: String,
    labels: BTreeMap<String, String>,
    samples: Vec<ExportSample>,
}

// formal: core — Refuse a reporting export containing an ambiguous series name. | sandbox_metrics::export::reporting::admit_strict
pub fn decode_export(body: &[u8], selection: &Selection<'_>) -> Result<Vec<PhysicalSeries>> {
    let export = decode_reporting_export(body, selection)?;
    if !admit_strict(export.ambiguous_names.len()) {
        return Err(invalid());
    }
    Ok(export.series)
}

// formal: core — Withhold only names with conflicting samples or multiple label sets, preserving the remaining order and values. | reporting assembly | The name map and set supply presence and ordered output. The name transition applies to each admitted physical series. | sandbox_metrics::export::reporting::report_name
pub fn decode_reporting_export(body: &[u8], selection: &Selection<'_>) -> Result<ReportingExport> {
    let mut named = BTreeMap::new();
    let mut ambiguous_names = BTreeSet::new();
    for mut series in decode_series(body, selection)? {
        let withheld = ambiguous_names.contains(&series.name);
        let present = named.contains_key(&series.name);
        let clean =
            !withheld && !present && normalize_samples(&mut series.samples, SampleMode::Reporting);
        match report_name(withheld, present, clean) {
            NameAction::Insert => {
                named.insert(
                    series.name.clone(),
                    PhysicalSeries {
                        metric: selection.metric,
                        name: series.name,
                        labels: series.labels,
                        samples: series
                            .samples
                            .into_iter()
                            .map(|(timestamp_ms, bits)| Sample {
                                at: timestamp_ms as f64 / 1000.0,
                                value: bits.map(f64::from_bits),
                            })
                            .collect(),
                    },
                );
            }
            NameAction::Withhold => {
                named.remove(&series.name);
                ambiguous_names.insert(series.name);
            }
            NameAction::KeepWithheld => {}
        }
    }
    Ok(ReportingExport {
        series: named.into_values().collect(),
        ambiguous_names,
    })
}

// formal: core — Require complete raw samples with unmodified timestamps and exact duplicate value bits. | raw assembly | Normalization uses the raw comparison and each retained optional reading passes through the presence rule. | sandbox_metrics::export::samples::raw_reading
pub fn decode_raw_export(body: &[u8], selection: &Selection<'_>) -> Result<Vec<RawPhysicalSeries>> {
    let mut raw = Vec::new();
    for mut series in decode_series(body, selection)? {
        if !normalize_samples(&mut series.samples, SampleMode::Raw) {
            return Err(invalid());
        }
        let mut samples = Vec::with_capacity(series.samples.len());
        for (timestamp_ms, bits) in series.samples {
            let bits = raw_reading(bits).map_err(|()| invalid())?;
            samples.push(RawSample {
                timestamp_ms,
                value: f64::from_bits(bits),
            });
        }
        raw.push(RawPhysicalSeries {
            metric: selection.metric,
            name: series.name,
            labels: series.labels,
            samples,
        });
    }
    Ok(raw)
}

// formal: core — Require the selected source, bounded timestamps and finite nonnegative values before grouping rows by their complete label set. | JSON export boundary | Serde supplies typed rows and the label map supplies exact observed fields. Check each row and each sample before returning ordered groups. | sandbox_metrics::export::admission::admit_row
fn decode_series(body: &[u8], selection: &Selection<'_>) -> Result<Vec<DecodedSeries>> {
    selection.validate()?;
    let (from_ms, to_ms) =
        export_window(body.len(), selection.from, selection.to).ok_or_else(invalid)?;
    let identity_label = selection.metric.identity_label();
    let scope = ExportScope {
        metric_name: selection.metric.name(),
        cluster: selection.cluster,
        namespace: selection.namespace,
        metrics_path: selection.metric.metrics_path(),
        is_volume: selection.metric.is_volume(),
        names: selection.names,
    };
    let mut series: BTreeMap<BTreeMap<String, String>, DecodedSeries> = BTreeMap::new();
    for line in body.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
        let row: Export = serde_json::from_slice(line).map_err(|_| invalid())?;
        let name = row.metric.get(identity_label);
        let fields = RowFields {
            metric_name: row.metric.get("__name__").map(String::as_str),
            cluster: row.metric.get("cluster").map(String::as_str),
            namespace: row.metric.get("namespace").map(String::as_str),
            job: row.metric.get("job").map(String::as_str),
            metrics_path: row.metric.get("metrics_path").map(String::as_str),
            container: row.metric.get("container").map(String::as_str),
            value_count: row.values.len(),
            timestamp_count: row.timestamps.len(),
        };
        let name = admit_row(&scope, name, fields).ok_or_else(invalid)?;
        // Split lines with identical labels form one physical series.
        // Separate physical incarnations can share the exported name.
        let entry = series
            .entry(row.metric.clone())
            .or_insert_with(|| DecodedSeries {
                name: name.clone(),
                labels: row.metric.clone(),
                samples: Vec::new(),
            });
        for (timestamp_ms, value) in row.timestamps.into_iter().zip(row.values) {
            let bits = value.map(f64::to_bits);
            if !admit_reading(from_ms, to_ms, timestamp_ms, bits) {
                return Err(invalid());
            }
            entry.samples.push((timestamp_ms, bits));
        }
    }
    Ok(series.into_values().collect())
}

// formal: core — Sort samples stably, reject conflicts at one timestamp and retain the first occurrence of each accepted timestamp. | stable normalization | The standard stable sort makes equal timestamps adjacent without changing their input order. The compactor returns the exact successful prefix. | sandbox_metrics::export::samples::compact_samples
fn normalize_samples(samples: &mut Vec<ExportSample>, mode: SampleMode) -> bool {
    samples.sort_by_key(|&(timestamp_ms, _)| timestamp_ms);
    let Some(retained) = compact_samples(samples, mode) else {
        return false;
    };
    samples.truncate(retained);
    true
}

// formal: no decision — Construct the fixed invalid-export error.
fn invalid() -> MetricsExportError {
    MetricsExportError::InvalidResponse
}
