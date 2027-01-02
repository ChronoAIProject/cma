//! Assemble observational Sandbox usage rows and fleet counters.
use crate::{
    fleet_summary::Fleet,
    metric_rollups::LiveReading,
    report_inventory_rules::report_inventory_owner,
    report_projection_rules::{
        fleet_row_count, keep_report_bucket, use_live_projection, FleetRowFacts,
    },
    sandbox_metrics::*,
    sandbox_usage::SandboxUsage,
};
use std::collections::BTreeMap;

pub struct Accumulator {
    pub allocation: AllocatedPeriod,
    continuity: Option<allocation::Continuity>,
    pub expectations: Vec<allocation::Expectation>,
    pub metrics: [Aggregate; 3],
    pub buckets: [BTreeMap<u64, series::Bucket>; 3],
}
impl Default for Accumulator {
    // formal: no decision — Initialize the accumulator with the original empty counters and complete allocation coverage.
    fn default() -> Self {
        Self {
            allocation: AllocatedPeriod {
                complete: true,
                ..Default::default()
            },
            continuity: None,
            expectations: Vec::new(),
            metrics: Default::default(),
            buckets: Default::default(),
        }
    }
}
impl Accumulator {
    // formal: core — Delegate the original coverage and continuity fold with the actual retained allocation. | sandbox_metrics::allocation::midnight::Continuity::merge_slice
    pub fn add_allocation(&mut self, projection: allocation::Projection) {
        projection.merge_into(
            &mut self.allocation,
            &mut self.continuity,
            &mut self.expectations,
        );
    }
    // formal: core — Apply the original sample sums and retain buckets with actual coverage or expectation. | report_projection_rules::keep_report_bucket
    pub fn add(&mut self, minutes: &[Minute], query: &ReportQuery, range: Range) {
        for (metric, total) in [Metric::Cpu, Metric::Memory, Metric::Disk]
            .into_iter()
            .zip(&mut self.metrics)
        {
            for minute in minutes {
                total.merge(&minute.metrics[metric.index()]);
            }
            for b in series::buckets(minutes, metric, range, query.step_seconds) {
                if !keep_report_bucket(b.covered_seconds == 0., b.expected_seconds == 0.) {
                    continue;
                }
                self.buckets[metric.index()]
                    .entry(b.from)
                    .and_modify(|v| v.merge_time(&b))
                    .or_insert(b);
            }
        }
    }
    // formal: core — Admit live evidence using the row's actual owner, retained timestamp and report cutoff. | report_projection_rules::use_live_projection
    pub fn row(
        &self,
        state: &SandboxUsage,
        live: Option<&LiveReading>,
        report: &Report,
        metadata: RowMetadata,
    ) -> Row {
        let allocation = state.current_allocation();
        let measurements = [Metric::Cpu, Metric::Memory, Metric::Disk].map(|metric| {
            let mut a = self.metrics[metric.index()].clone();
            let expected = if metric == Metric::Disk {
                self.allocation.disk_retained_seconds
            } else {
                self.allocation.uptime_seconds
            };
            let unknown =
                (expected - a.expected_seconds).max(0.) + self.allocation.unknown_seconds as f64;
            a.expected_seconds = a.expected_seconds.max(expected);
            if let Some(live) = live {
                let current = &live.metrics[metric.index()];
                if use_live_projection(
                    report_inventory_owner(state.owner.as_str(), &live.owner),
                    current.observed_at > a.observed_at,
                    current
                        .observed_at
                        .is_some_and(|t| t <= report.as_of as f64),
                ) {
                    a.observed_at = current.observed_at;
                    a.latest = current.latest;
                    a.latest_capacity = current.latest_capacity;
                }
            }
            Measurement::project(&a, metric, report.as_of, allocation.running, unknown)
        });
        let [cpu, memory, disk] = measurements;
        Row {
            sandbox_id: state.sandbox_id.to_string(),
            name: state.name.clone(),
            owner: Owner {
                subject: state.owner.to_string(),
                display_name: None,
            },
            status: metadata.status,
            lifecycle: None,
            runtime_version: metadata.runtime_version,
            agent_count: metadata.agent_count,
            last_activity_at: metadata.last_activity_at,
            allocation: Capacity {
                cpu_cores: allocation.cpu_millis as f64 / 1000.,
                memory_bytes: allocation.memory_mib as f64 * 1_048_576.,
                disk_bytes: allocation.disk_gib as f64 * 1_073_741_824.,
            },
            allocated_period: self.allocation.clone(),
            measured: Measured { cpu, memory, disk },
            billing: Billing::default(),
            shared_sandbox_usage: report.query.filters.agent_id.is_some(),
        }
    }
}
pub struct RowMetadata {
    pub status: String,
    pub runtime_version: Option<String>,
    pub agent_count: u64,
    pub last_activity_at: Option<u64>,
}

// formal: core — Select fleet running, coverage and exclusion from the original measurement fields. | report_projection_rules::fleet_row_count
pub fn add_summary(summary: &mut Summary, row: &Row, aggregate: &mut Fleet, value: &Accumulator) {
    let metric_incomplete = |metric: &Measurement| {
        metric.coverage_ratio.is_none_or(|value| value < 0.999)
            || metric.unknown_mapping_seconds > 0.0
    };
    let count = fleet_row_count(&FleetRowFacts {
        stopped: row.measured.cpu.state == MetricState::NotRunning,
        cpu: row.measured.cpu.latest.is_some(),
        memory: row.measured.memory.latest.is_some(),
        disk: row.measured.disk.latest.is_some(),
        cpu_incomplete: metric_incomplete(&row.measured.cpu),
        memory_incomplete: metric_incomplete(&row.measured.memory),
        disk_incomplete: metric_incomplete(&row.measured.disk),
    });
    summary.sandbox_count += 1;
    summary.running_count += count.running;
    summary.allocated_period.merge(&row.allocated_period);
    summary.total_allocated_capacity.cpu_cores += row.allocation.cpu_cores;
    summary.total_allocated_capacity.memory_bytes += row.allocation.memory_bytes;
    summary.total_allocated_capacity.disk_bytes += row.allocation.disk_bytes;
    if count.covered_cpu {
        summary.covered_allocated_capacity.cpu_cores += row.allocation.cpu_cores;
    }
    if count.covered_memory {
        summary.covered_allocated_capacity.memory_bytes += row.allocation.memory_bytes;
    }
    if count.covered_disk {
        summary.covered_allocated_capacity.disk_bytes += row.allocation.disk_bytes;
    }
    summary.excluded_count += count.excluded;
    aggregate.add(row, &value.metrics);
}
