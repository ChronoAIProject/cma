//! Gauge window coverage and continuity for a metric series.
use super::*;

pub(super) struct GaugeWindow {
    from: usize,
    through: usize,
    always_inside: std::ops::RangeInclusive<usize>,
    duration: u64,
    end_offset: crate::alv2::evidence::Elapsed,
    first_offset: crate::alv2::evidence::Elapsed,
    origin: Stamp,
}

impl GaugeWindow {
    fn bounds(&self) -> crate::alv2::multireplica::idle::GaugeBounds {
        crate::alv2::multireplica::idle::GaugeBounds {
            start_lower: -self.first_offset.upper_ns,
            start_upper: -self.first_offset.lower_ns,
            end_lower: self.end_offset.lower_ns - self.first_offset.upper_ns,
            end_upper: self.end_offset.upper_ns - self.first_offset.lower_ns,
            duration: self.duration,
        }
    }
}

impl MetricSeries {
    pub(super) fn check_window(
        &mut self,
        window: &Measure,
        clocks: &[Clock],
        max_gap_ns: u64,
    ) -> Checked<()> {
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

    pub(in crate::alv2::multireplica) fn validate_memory(
        &self,
        policy: crate::alv2::multireplica::idle::MemoryPolicy,
    ) -> Checked<()> {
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
        crate::alv2::multireplica::idle::validate_bracketed_memory(
            &points,
            first..=last,
            window.bounds(),
            policy,
        )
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
) -> Checked<crate::alv2::evidence::Elapsed> {
    sample_latency(start, end, clocks).map_err(|error| match error {
        Error::Invalid("unknown clock") => CheckError::Blocked("missing_metric_clock"),
        _ => CheckError::Failed("invalid_metric_stamp"),
    })
}
