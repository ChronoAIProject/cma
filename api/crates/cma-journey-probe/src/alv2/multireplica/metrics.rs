use super::{present, require, CheckError, Checked, Process, SECOND};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Window {
    /// Lower elapsed bound from aligned source clocks.
    pub(crate) lower_ns: u64,
    /// Upper elapsed bound from aligned source clocks.
    pub(crate) upper_ns: u64,
}

impl Window {
    pub(crate) fn validate(self) -> Checked<()> {
        require(self.lower_ns <= self.upper_ns, "inconsistent_window_bounds")
    }
}

/// Endpoints have already been checked against the shared clock registry. The
/// caller must use exact local ticks or conservative cross-clock bounds.
#[cfg(test)]
pub(crate) fn elapsed_from_aligned_utc(
    start_ns: i128,
    start_uncertainty_ns: u64,
    end_ns: i128,
    end_uncertainty_ns: u64,
) -> Checked<Window> {
    let uncertainty = i128::from(start_uncertainty_ns) + i128::from(end_uncertainty_ns);
    let central = present(end_ns.checked_sub(start_ns), "elapsed_overflow")?;
    let lower = present(central.checked_sub(uncertainty), "elapsed_overflow")?;
    let upper = present(central.checked_add(uncertainty), "elapsed_overflow")?;
    if upper < 0 {
        return Err(CheckError::Failed("reversed_clock_order"));
    }
    Ok(Window {
        lower_ns: u64::try_from(lower).map_err(|_| CheckError::Blocked("unproved_clock_order"))?,
        upper_ns: u64::try_from(upper).map_err(|_| CheckError::Blocked("elapsed_overflow"))?,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Point {
    /// Offset within the observed window, in nanoseconds.
    pub(crate) time_ns: u64,
    pub(crate) value: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Series<'a> {
    pub(crate) process: Process<'a>,
    pub(crate) points: &'a [Point],
}

impl Series<'_> {
    pub(crate) fn coverage(&self, duration_ns: u64, max_gap_ns: u64) -> Checked<u64> {
        let first = present(self.points.first(), "missing_metric_series")?;
        let last = present(self.points.last(), "missing_metric_series")?;
        if duration_ns == 0 || max_gap_ns == 0 || first.time_ns != 0 || last.time_ns != duration_ns
        {
            return Err(CheckError::Blocked("metric_window_incomplete"));
        }
        let mut observed_gap = 0;
        for pair in self.points.windows(2) {
            let gap = pair[1]
                .time_ns
                .checked_sub(pair[0].time_ns)
                .filter(|gap| *gap > 0)
                .ok_or(CheckError::Failed("nonmonotonic_metric_stamps"))?;
            if gap > max_gap_ns {
                return Err(CheckError::Blocked("metric_observation_gap"));
            }
            observed_gap = observed_gap.max(gap);
        }
        Ok(observed_gap)
    }

    pub(crate) fn counter_delta(&self, duration_ns: u64, max_gap_ns: u64) -> Checked<u64> {
        self.coverage(duration_ns, max_gap_ns)?;
        if self
            .points
            .windows(2)
            .any(|pair| pair[0].value > pair[1].value)
        {
            return Err(CheckError::Blocked(
                "counter_reset_or_inconsistent_incarnation",
            ));
        }
        let first = self
            .points
            .first()
            .ok_or(CheckError::Blocked("missing_metric_series"))?;
        let last = self
            .points
            .last()
            .ok_or(CheckError::Blocked("missing_metric_series"))?;
        Ok(last.value - first.value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct HttpAttempt {
    pub(crate) outcome: HttpOutcome,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HttpOutcome {
    Response(u16),
    UnexpectedTransportFailure,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct HttpCounts {
    pub(crate) attempts: usize,
    pub(crate) server_errors: usize,
    pub(crate) transport_failures: usize,
}

pub(crate) fn http_counts(attempts: &[HttpAttempt]) -> Checked<HttpCounts> {
    if attempts.is_empty() {
        return Err(CheckError::Blocked("missing_public_http_attempts"));
    }
    let mut counts = HttpCounts {
        attempts: attempts.len(),
        server_errors: 0,
        transport_failures: 0,
    };
    for attempt in attempts {
        match attempt.outcome {
            HttpOutcome::Response(500..=599) => counts.server_errors += 1,
            HttpOutcome::Response(100..=499) => {}
            HttpOutcome::Response(_) => return Err(CheckError::Failed("invalid_http_status")),
            HttpOutcome::UnexpectedTransportFailure => counts.transport_failures += 1,
        }
    }
    Ok(counts)
}

pub(crate) fn healthy_http(attempts: &[HttpAttempt]) -> Checked<()> {
    let counts = http_counts(attempts)?;
    require(counts.server_errors == 0, "public_http_5xx")?;
    require(
        counts.transport_failures == 0,
        "unexpected_transport_failure",
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct AttemptCounts {
    pub(crate) attempts: u64,
    pub(crate) failures: u64,
}

impl AttemptCounts {
    fn validate(self) -> Checked<()> {
        require(
            self.failures <= self.attempts,
            "invalid_counter_denominator",
        )?;
        if self.attempts == 0 {
            return Err(CheckError::Blocked("missing_counter_attempts"));
        }
        Ok(())
    }

    pub(crate) fn cas(self) -> Checked<()> {
        self.validate()?;
        require(
            100 * u128::from(self.failures) < u128::from(self.attempts),
            "cas_conflict_rate",
        )
    }

    pub(crate) fn relay(self) -> Checked<()> {
        self.validate()?;
        require(self.failures == 0, "relay_failure_rate")
    }
}

/// CPU time in nanoseconds against the approved per-process denominator.
pub(crate) fn idle_cpu(cpu_ns: u64, duration_lower_ns: u64, millicores: u32) -> Checked<()> {
    if duration_lower_ns == 0 || millicores == 0 {
        return Err(CheckError::Blocked("missing_cpu_denominator"));
    }
    require(
        100_000 * u128::from(cpu_ns) < 3 * u128::from(duration_lower_ns) * u128::from(millicores),
        "idle_cpu_percentage",
    )
}

pub(crate) fn equal_capacity_cpu_balance(spent_cpu_ns: &[u64]) -> Checked<()> {
    if spent_cpu_ns.is_empty() {
        return Err(CheckError::Blocked("missing_cpu_series"));
    }
    let total: u128 = spent_cpu_ns.iter().map(|&usage| u128::from(usage)).sum();
    if total == 0 {
        return Err(CheckError::Blocked("zero_cpu_mean"));
    }
    let replicas = spent_cpu_ns.len() as u128;
    for &usage in spent_cpu_ns {
        // abs(n × usage − sum) / sum < 1/5. The common window and CPU
        // capacity cancel out of both numerator and denominator.
        let deviation = (replicas * u128::from(usage)).abs_diff(total);
        require(
            deviation <= (total - 1) / 5,
            "mixed_cpu_mean_relative_imbalance",
        )?;
    }
    Ok(())
}

pub(crate) fn nearest_rank_p95(values_ns: &[u64]) -> Option<u64> {
    if values_ns.is_empty() {
        return None;
    }
    let mut sorted = values_ns.to_vec();
    let index = sorted.len() - 1 - sorted.len() / 20;
    Some(*sorted.select_nth_unstable(index).1)
}

pub(crate) fn mean_commit_start(samples_ns: &[u64]) -> Checked<()> {
    if samples_ns.is_empty() {
        return Err(CheckError::Blocked("missing_commit_to_work_observations"));
    }
    let sum: u128 = samples_ns.iter().map(|&ns| u128::from(ns)).sum();
    require(
        sum < (samples_ns.len() as u128) * u128::from(SECOND / 200),
        "mean_commit_to_work_start",
    )
}
