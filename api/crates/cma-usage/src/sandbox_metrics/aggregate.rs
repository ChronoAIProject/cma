//! Reset-aware counter deltas and bounded gauge holds, before any aggregation.
use super::{
    aggregate_rules::{
        binding_resolution, series_plan, series_selection, BindingDecision, BindingIdentity,
        IntegrationMode, SeriesIdentity, SeriesRole, SeriesSelection,
    },
    model::option_max,
    model::option_min,
    Aggregate, Binding, BindingKind, Metric, MetricsError, Minute, ProofStatus, Range, Result,
};
use cma_sandbox_contract::sandbox_metrics::{PhysicalSeries, Sample, SourceMetric};
use std::collections::BTreeMap;

pub fn aggregate(
    bindings: &[Binding],
    series: &[PhysicalSeries],
    range: Range,
) -> Result<Vec<Minute>> {
    aggregate_observing(bindings, series, range, &mut |_, _, _, _| {})
}

// Sample validation, integration and observer calls use floating point.
// formal: core — Apply aggregate_window, binding_resolution, series_plan and series_selection to the retained identities. | sandbox_metrics::aggregate_rules::binding_resolution
pub(crate) fn aggregate_observing(
    bindings: &[Binding],
    series: &[PhysicalSeries],
    range: Range,
    observe: &mut impl FnMut(&Binding, Metric, f64, f64),
) -> Result<Vec<Minute>> {
    if !crate::rules::aggregate_window(range.seconds()) {
        return Err(MetricsError::Invalid(
            "aggregate chunk exceeds one day".into(),
        ));
    }
    let candidates: Vec<_> = bindings
        .iter()
        .map(|binding| BindingIdentity {
            id: &binding.id,
            physical_key: binding.physical_key(),
            proof_range: binding.range(range.to),
            verified: binding.proof_status == ProofStatus::Verified,
        })
        .collect();
    let identities: Vec<_> = series.iter().map(project_series).collect();
    let mut minutes = BTreeMap::new();
    let mut included = Vec::new();
    for (binding, identity) in bindings.iter().zip(&candidates) {
        // Contradictory physical overlap is checked before suppressing a repeated ID.
        let supported = match binding_resolution(identity, &candidates, range, &mut included) {
            BindingDecision::Skip => continue,
            BindingDecision::Conflict => return Err(MetricsError::Unavailable),
            BindingDecision::Include(supported) => supported,
        };
        let plan = series_plan(
            binding.kind == BindingKind::Home,
            &binding.volume_name,
            binding.pod_name.as_ref(),
            &binding.cluster,
            &binding.namespace,
        );
        for primary in std::iter::once(plan.primary).chain(plan.second) {
            let metric = match primary.identity.role {
                SeriesRole::CpuCounter => Metric::Cpu,
                SeriesRole::WorkingSet => Metric::Memory,
                SeriesRole::VolumeUsed => Metric::Disk,
                SeriesRole::VolumeCapacity => unreachable!("capacity is a separate lookup"),
            };
            visit(
                &mut minutes,
                supported.from as f64,
                supported.to as f64,
                metric,
                |v, seconds| v.expected_seconds += seconds,
            );
            let Some(samples) = select_series(primary.identity, series, &identities)? else {
                continue;
            };
            validate_samples(&samples.samples)?;
            let capacity = select_series(plan.capacity, series, &identities)?;
            if let Some(capacity) = capacity {
                validate_samples(&capacity.samples)?;
            }
            let bound = binding.range(u64::MAX);
            let capacity_samples: Vec<_> = capacity
                .into_iter()
                .flat_map(|s| &s.samples)
                .filter(|s| s.at >= bound.from as f64 && s.at < bound.to as f64)
                .copied()
                .collect();
            let samples: Vec<_> = samples
                .samples
                .iter()
                .copied()
                .filter(|s| s.at >= bound.from as f64 && s.at < bound.to as f64)
                .collect();
            let mut observed = |metric, from, to| observe(binding, metric, from, to);
            if matches!(primary.mode, IntegrationMode::Counter) {
                counters(
                    &mut minutes,
                    &samples,
                    supported,
                    binding.cpu_limit_cores,
                    &mut observed,
                );
            } else {
                gauges(
                    &mut minutes,
                    &samples,
                    supported,
                    metric,
                    binding.memory_limit_bytes,
                    &capacity_samples,
                    &mut observed,
                );
            }
        }
    }
    Ok(minutes.into_values().collect())
}
// formal: no decision — Borrow the series name and cluster and namespace labels and carry the source metric tag.
fn project_series(series: &PhysicalSeries) -> SeriesIdentity<'_> {
    SeriesIdentity {
        role: match series.metric {
            SourceMetric::CpuCounter => SeriesRole::CpuCounter,
            SourceMetric::WorkingSet => SeriesRole::WorkingSet,
            SourceMetric::VolumeUsed => SeriesRole::VolumeUsed,
            SourceMetric::VolumeCapacity => SeriesRole::VolumeCapacity,
        },
        name: Some(&series.name),
        cluster: series.labels.get("cluster"),
        namespace: series.labels.get("namespace"),
    }
}

// formal: core — Resolve the selected index into the parallel series slice or apply the ambiguity refusal. | sandbox_metrics::aggregate_rules::series_selection
fn select_series<'a>(
    expected: SeriesIdentity<'_>,
    series: &'a [PhysicalSeries],
    identities: &[SeriesIdentity<'_>],
) -> Result<Option<&'a PhysicalSeries>> {
    match series_selection(expected, identities) {
        SeriesSelection::Missing => Ok(None),
        SeriesSelection::Unique(index) => Ok(Some(&series[index])),
        SeriesSelection::Ambiguous => Err(MetricsError::Unavailable),
    }
}

fn validate_samples(samples: &[Sample]) -> Result<()> {
    if samples.iter().any(|s| {
        !s.at.is_finite()
            || s.value
                .is_some_and(|value| !value.is_finite() || value < 0.0)
    }) || samples.windows(2).any(|w| w[0].at >= w[1].at)
    {
        Err(MetricsError::Unavailable)
    } else {
        Ok(())
    }
}
fn counters(
    minutes: &mut BTreeMap<u64, Minute>,
    samples: &[Sample],
    range: Range,
    capacity: Option<f64>,
    observe: &mut impl FnMut(Metric, f64, f64),
) {
    let mut baseline = 0;
    for (i, pair) in samples.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let dt = b.at - a.at;
        let (Some(a_value), Some(b_value)) = (a.value, b.value) else {
            baseline = i + 1;
            continue;
        };
        if dt > 90.0 || b_value < a_value {
            baseline = i + 1;
            continue;
        }
        while baseline < i && samples[baseline].at < b.at - 120.0 {
            baseline += 1;
        }
        let start = samples[baseline];
        let start_value = start.value.expect("counter baseline follows the last gap");
        let display = (b_value - start_value) / (b.at - start.at);
        let rate = (b_value - a_value) / dt;
        add(
            minutes,
            Segment {
                from: a.at.max(range.from as f64),
                to: b.at.min(range.to as f64),
                value: rate,
                envelope: display,
                observed_at: b.at,
                capacity,
            },
            Metric::Cpu,
            observe,
        );
    }
}
fn gauges(
    minutes: &mut BTreeMap<u64, Minute>,
    samples: &[Sample],
    range: Range,
    metric: Metric,
    memory_capacity: Option<f64>,
    capacities: &[Sample],
    observe: &mut impl FnMut(Metric, f64, f64),
) {
    for (i, sample) in samples.iter().enumerate() {
        let Some(value) = sample.value else {
            continue;
        };
        let end = samples
            .get(i + 1)
            .map_or(range.to as f64, |next| next.at)
            .min(sample.at + 90.0)
            .min(range.to as f64);
        let mut from = sample.at.max(range.from as f64);
        while from < end {
            let mut to = end;
            let capacity = if metric == Metric::Disk {
                // Capacity has its own scrape clock. Split at changes and
                // expiry so its denominator covers precisely the same time
                // as the corresponding usage numerator, with no stale hold.
                let next = capacities.partition_point(|s| s.at <= from);
                if let Some(sample) = capacities.get(next) {
                    to = to.min(sample.at);
                }
                next.checked_sub(1).and_then(|i| {
                    let sample = capacities[i];
                    let value = sample.value?;
                    (from < sample.at + 90.0).then(|| {
                        to = to.min(sample.at + 90.0);
                        value
                    })
                })
            } else {
                memory_capacity
            };
            add(
                minutes,
                Segment {
                    from,
                    to,
                    value,
                    envelope: value,
                    observed_at: sample.at,
                    capacity,
                },
                metric,
                observe,
            );
            from = to;
        }
    }
}
struct Segment {
    from: f64,
    to: f64,
    value: f64,
    envelope: f64,
    observed_at: f64,
    capacity: Option<f64>,
}
fn add(
    minutes: &mut BTreeMap<u64, Minute>,
    s: Segment,
    metric: Metric,
    observe: &mut impl FnMut(Metric, f64, f64),
) {
    if s.from < s.to {
        observe(metric, s.from, s.to);
    }
    visit(minutes, s.from, s.to, metric, |v, seconds| {
        v.integral += s.value * seconds;
        v.display_integral += s.envelope * seconds;
        v.covered_seconds += seconds;
        if let Some(capacity) = s.capacity.filter(|v| v.is_finite() && *v > 0.0) {
            v.capacity_integral += capacity * seconds;
            v.capacity_usage_integral += s.envelope * seconds;
            v.capacity_covered_seconds += seconds;
        }
        v.min = option_min(v.min, Some(s.envelope));
        v.max = option_max(v.max, Some(s.envelope));
        v.available_from = option_min(v.available_from, Some(s.from));
        if v.observed_at.is_none_or(|at| s.observed_at >= at) {
            v.observed_at = Some(s.observed_at);
            v.latest = Some(s.envelope);
            v.latest_capacity = s.capacity;
        }
    });
}
fn visit(
    minutes: &mut BTreeMap<u64, Minute>,
    from: f64,
    to: f64,
    metric: Metric,
    mut apply: impl FnMut(&mut Aggregate, f64),
) {
    if from >= to {
        return;
    }
    let mut at = (from as u64) / 60 * 60;
    while (at as f64) < to {
        let next = at + 60;
        let seconds = (next as f64).min(to) - (at as f64).max(from);
        let minute = minutes.entry(at).or_insert_with(|| Minute {
            from: at,
            to: next,
            ..Default::default()
        });
        apply(&mut minute.metrics[metric.index()], seconds);
        at = next;
    }
}
pub fn totals(minutes: &[Minute]) -> [Aggregate; 3] {
    let mut result = [
        Aggregate::default(),
        Aggregate::default(),
        Aggregate::default(),
    ];
    for minute in minutes {
        for (total, value) in result.iter_mut().zip(&minute.metrics) {
            total.merge(value);
        }
    }
    result
}
