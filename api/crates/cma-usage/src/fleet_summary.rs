//! Fleet values sum Sandbox projections; time statistics retain their units.
use crate::fleet_display::{fleet_display, fleet_incomplete, FleetDisplay, FleetEvidence, FleetSampleStatus};
use crate::sandbox_metrics::{model, series, *};

#[derive(Default)]
pub struct Fleet {
    pub totals: [Aggregate; 3],
    means: [Option<f64>; 3],
    peaks: [Option<f64>; 3],
    latest: [Option<f64>; 3],
    latest_observed_at: [Option<f64>; 3],
    latest_missing_observed_at: [bool; 3],
    last_observed: [Option<f64>; 3],
    last_observed_at: [Option<f64>; 3],
    incomplete_latest: [bool; 3],
    unknown: [f64; 3],
    filesystem_capacity: Option<f64>,
}
impl Fleet {
    // formal: core — Fold the observed values with their original floating-point arithmetic and classify each row from its actual state. | fleet_display::fleet_incomplete
    pub fn add(&mut self, row: &Row, statistics: &[Aggregate; 3]) {
        for (i, m) in [&row.measured.cpu, &row.measured.memory, &row.measured.disk]
            .into_iter()
            .enumerate()
        {
            self.totals[i].merge(&statistics[i]);
            // The row includes allocation-derived unknown intervals and latest
            // live readings, which cannot be inferred from finalized rollups.
            self.totals[i].expected_seconds += m.expected_seconds - statistics[i].expected_seconds;
            self.means[i] = series::sum(self.means[i], m.mean);
            self.peaks[i] = series::sum(self.peaks[i], m.max);
            if let Some(latest) = m.latest {
                self.latest[i] = series::sum(self.latest[i], Some(latest));
                if let Some(observed_at) = m.observed_at.filter(|ts| ts.is_finite()) {
                    self.latest_observed_at[i] =
                        model::option_min(self.latest_observed_at[i], Some(observed_at));
                } else {
                    self.latest_missing_observed_at[i] = true;
                }
            }
            if let Some(last_observed) = m.last_observed.or(m.latest) {
                self.last_observed[i] = series::sum(self.last_observed[i], Some(last_observed));
                self.last_observed_at[i] = model::option_min(
                    self.last_observed_at[i],
                    m.observed_at.filter(|ts| ts.is_finite()),
                );
            }
            let status = match m.state {
                MetricState::NotRunning => FleetSampleStatus::NotRunning,
                MetricState::Unmounted => FleetSampleStatus::Unmounted,
                MetricState::Ok => FleetSampleStatus::Complete,
                MetricState::Partial
                | MetricState::Stale
                | MetricState::Unavailable
                | MetricState::Unattributed => FleetSampleStatus::Incomplete,
            };
            self.incomplete_latest[i] |= fleet_incomplete(
                status,
                i == Metric::Disk.index(),
                row.allocation.disk_bytes > 0.0,
                m.latest.is_some(),
            );
            self.unknown[i] += m.unknown_mapping_seconds;
        }
        if row.measured.disk.latest.is_some() {
            self.filesystem_capacity = series::sum(
                self.filesystem_capacity,
                row.measured.disk.filesystem_capacity_bytes,
            );
        }
    }
    // formal: core — Derive the fleet state from the original floating-point evidence and the actual missing or stale contributor flags. | fleet_display::fleet_display
    pub fn measured(&self, at: u64, running: bool) -> Measured {
        let [cpu, memory, disk] = [Metric::Cpu, Metric::Memory, Metric::Disk].map(|metric| {
            let i = metric.index();
            let mut m = Measurement::project(&self.totals[i], metric, at, running, self.unknown[i]);
            m.mean = self.means[i];
            m.max = self.peaks[i];
            let display = fleet_display(&FleetEvidence {
                running,
                disk: metric == Metric::Disk,
                latest_present: self.latest[i].is_some(),
                timestamp_fresh: self.latest_observed_at[i].is_some_and(|sample| is_fresh(at, sample)),
                missing_latest_timestamp: self.latest_missing_observed_at[i],
                incomplete_latest: self.incomplete_latest[i],
                unknown_mapping: self.unknown[i] > 0.0,
                coverage_incomplete: m.coverage_ratio.is_none_or(|coverage| coverage < 0.999),
                last_value_present: self.last_observed[i].is_some(),
                last_timestamp_present: self.last_observed_at[i].is_some(),
            });
            m.state = match display {
                FleetDisplay::LatestComplete => MetricState::Ok,
                FleetDisplay::LatestPartial => MetricState::Partial,
                FleetDisplay::Stale => MetricState::Stale,
                FleetDisplay::Unavailable => MetricState::Unavailable,
                FleetDisplay::Unmounted => MetricState::Unmounted,
                FleetDisplay::NotRunning => MetricState::NotRunning,
            };
            match display {
                FleetDisplay::LatestComplete | FleetDisplay::LatestPartial => {
                    m.latest = self.latest[i];
                    m.last_observed = self.latest[i];
                    // The oldest contributor determines the freshness of the sum.
                    m.observed_at = self.latest_observed_at[i];
                    if metric == Metric::Disk {
                        m.filesystem_capacity_bytes = self.filesystem_capacity;
                    }
                }
                _ => {
                    m.latest = None;
                    m.last_observed = self.last_observed[i];
                    m.observed_at = self.last_observed_at[i];
                    if metric == Metric::Disk {
                        m.filesystem_capacity_bytes = None;
                    }
                }
            }
            m
        });
        Measured { cpu, memory, disk }
    }
}

// formal: blocked — Apply the original finite floating-point timestamp and freshness threshold before fleet_display. | fleet_summary::fleet_uses_the_oldest_timestamp_and_keeps_unaged_values_as_stale
fn is_fresh(at: u64, observed_at: f64) -> bool {
    observed_at.is_finite() && at as f64 - observed_at <= FRESHNESS_SECONDS as f64
}
