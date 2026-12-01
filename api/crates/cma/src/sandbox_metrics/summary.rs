//! Fleet values sum Sandbox projections; time statistics retain their units.
use layer2_core::sandbox_metrics::{model, series, *};

#[derive(Default)]
pub(super) struct Fleet {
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
            self.incomplete_latest[i] |= match m.state {
                MetricState::NotRunning => false,
                MetricState::Unmounted => {
                    i == Metric::Disk.index() && row.allocation.disk_bytes > 0.0
                }
                MetricState::Ok => m.latest.is_none(),
                MetricState::Partial
                | MetricState::Stale
                | MetricState::Unavailable
                | MetricState::Unattributed => true,
            };
            self.unknown[i] += m.unknown_mapping_seconds;
        }
        if row.measured.disk.latest.is_some() {
            self.filesystem_capacity = series::sum(
                self.filesystem_capacity,
                row.measured.disk.filesystem_capacity_bytes,
            );
        }
    }
    pub fn measured(&self, at: u64, running: bool) -> Measured {
        let [cpu, memory, disk] = [Metric::Cpu, Metric::Memory, Metric::Disk].map(|metric| {
            let i = metric.index();
            let mut m = Measurement::project(&self.totals[i], metric, at, running, self.unknown[i]);
            m.mean = self.means[i];
            m.max = self.peaks[i];
            let latest_observed_at = (!self.latest_missing_observed_at[i])
                .then_some(self.latest_observed_at[i])
                .flatten();
            let latest_fresh = running
                && self.latest[i].is_some()
                && latest_observed_at.is_some_and(|sample| is_fresh(at, sample));
            if latest_fresh {
                m.latest = self.latest[i];
                m.last_observed = self.latest[i];
                // A sum of non-synchronous fresh observations is no fresher than
                // its oldest contributor; stale or excluded rows never age it.
                m.observed_at = latest_observed_at;
                m.state = if self.incomplete_latest[i]
                    || self.unknown[i] > 0.
                    || m.coverage_ratio.is_none_or(|c| c < 0.999)
                {
                    MetricState::Partial
                } else {
                    MetricState::Ok
                };
                if metric == Metric::Disk {
                    m.filesystem_capacity_bytes = self.filesystem_capacity;
                }
            } else {
                m.latest = None;
                m.last_observed = self.last_observed[i];
                m.observed_at = self.last_observed_at[i];
                m.state = if !running && metric != Metric::Disk {
                    MetricState::NotRunning
                } else if !running {
                    MetricState::Unmounted
                } else if m.observed_at.is_none() && m.last_observed.is_none() {
                    MetricState::Unavailable
                } else {
                    MetricState::Stale
                };
                if metric == Metric::Disk {
                    m.filesystem_capacity_bytes = None;
                }
            }
            m
        });
        Measured { cpu, memory, disk }
    }
}

fn is_fresh(at: u64, observed_at: f64) -> bool {
    observed_at.is_finite() && at as f64 - observed_at <= FRESHNESS_SECONDS as f64
}

#[cfg(test)]
#[path = "summary_tests.rs"]
mod tests;
