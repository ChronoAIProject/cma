//! Mixed-load metric counters bound to their verified source series.
use super::*;

pub(super) const ZERO: CounterDelta = CounterDelta { lower: 0, upper: 0 };

pub(super) fn verify_mixed_metrics(
    manifest: &Manifest,
    metrics: &[MetricSeries],
    ready: &[Process<'_>],
    projection: Option<&mixed::Evidence<'_>>,
) -> Checked<()> {
    let mut capacity = None;
    let mut cpu = Vec::new();
    let mut cas = ZERO;
    let mut conflicts = ZERO;
    let mut relay = ZERO;
    let mut failures = ZERO;
    for &process in ready {
        let replica = present(
            manifest.replicas.iter().find(|replica| {
                replica.r#ref.as_str() == process.replica
                    && replica.process_ref.as_str() == process.incarnation
            }),
            "workload_replica_capacity",
        )?;
        let millicores = replica.cpu_capacity_millicores.get();
        if millicores == 0 || capacity.is_some_and(|prior| prior != millicores) {
            return Err(CheckError::Blocked("no_common_approved_cpu_basis"));
        }
        capacity = Some(millicores);
        let used = unique_metric(
            metrics,
            process,
            "container_cpu_usage_seconds_total",
            Unit::Seconds,
        )?
        .delta()?;
        cpu.push(used);
        let [attempts, conflicts_for_process, pokes, failures_for_process] =
            mixed_counters(metrics, process)?;
        cas = cas.add(attempts)?;
        conflicts = conflicts.add(conflicts_for_process)?;
        relay = relay.add(pokes)?;
        failures = failures.add(failures_for_process)?;
        if let Some(input) = projection {
            let observed = present(
                input
                    .replicas
                    .iter()
                    .find(|replica| replica.cpu_time.process == process),
                "missing_mixed_replica_metrics",
            )?;
            require(
                u64::from(observed.approved_cpu_millicores) == millicores,
                "projected_cpu_capacity_disagrees_with_plan",
            )?;
            for (estimate, raw) in [
                (&observed.cpu_time, used),
                (&observed.cas_attempts, attempts),
                (&observed.cas_conflicts, conflicts_for_process),
                (&observed.relay_attempts, pokes),
                (&observed.relay_failures, failures_for_process),
            ] {
                require(
                    estimate.process == process
                        && raw.contains(
                            estimate.counter_delta(input.metric_duration_ns, input.max_gap_ns)?,
                        ),
                    "projected_counter_disagrees_with_source",
                )?;
            }
        }
    }
    if let Some(input) = projection {
        require(
            input.replicas.len() == ready.len(),
            "mixed_replica_metric_identity",
        )?;
    }
    if cas.lower == 0 || relay.lower == 0 {
        return Err(CheckError::Blocked("missing_counter_attempts"));
    }
    if 100 * u128::from(conflicts.lower) >= u128::from(cas.upper) {
        return Err(CheckError::Failed("cas_conflict_rate"));
    }
    if 100 * u128::from(conflicts.upper) >= u128::from(cas.lower) {
        return Err(CheckError::Blocked("uncertain_cas_conflict_rate"));
    }
    require(failures.lower == 0, "relay_failure_rate")?;
    if failures.upper != 0 {
        return Err(CheckError::Blocked("uncertain_relay_failure_rate"));
    }
    let lower_sum: u128 = cpu.iter().map(|value| u128::from(value.lower)).sum();
    let upper_sum: u128 = cpu.iter().map(|value| u128::from(value.upper)).sum();
    if lower_sum == 0 {
        return Err(CheckError::Blocked("zero_or_uncertain_cpu_mean"));
    }
    if cpu.iter().all(|value| value.lower == value.upper) {
        let values: Vec<_> = cpu.iter().map(|value| value.lower).collect();
        return crate::alv2::multireplica::metrics::equal_capacity_cpu_balance(&values);
    }
    let replicas = cpu.len() as u128;
    for value in cpu {
        let low = u128::from(value.lower);
        let high = u128::from(value.upper);
        let high_total = high + lower_sum - low;
        let low_total = low + upper_sum - high;
        let high_deviation = (replicas * high).saturating_sub(high_total);
        let low_deviation = low_total.saturating_sub(replicas * low);
        if 5 * high_deviation >= high_total || 5 * low_deviation >= low_total {
            return Err(CheckError::Blocked("uncertain_mixed_cpu_imbalance"));
        }
    }
    Ok(())
}

pub(super) fn mixed_counters(
    metrics: &[MetricSeries],
    process: Process<'_>,
) -> Checked<[CounterDelta; 4]> {
    let mut cas = None::<CounterDelta>;
    let mut conflicts = ZERO;
    let mut relay_attempts = None;
    let mut relay_outcomes = None::<CounterDelta>;
    let mut relay_failures = ZERO;
    let mut cas_labels = BTreeSet::new();
    let mut relay_labels = BTreeSet::new();
    for metric in metrics {
        if metric.process() != process {
            continue;
        }
        match metric.metric.as_str() {
            "cma_lifecycle_cas_attempts_total" => {
                let worker = present(metric.labels.get("worker"), "cas_worker_label")?.as_str();
                let outcome = present(metric.labels.get("outcome"), "cas_outcome_label")?.as_str();
                require(
                    metric.unit == Unit::Count
                        && matches!(
                            worker,
                            "sandbox"
                                | "workspace"
                                | "agent"
                                | "outbox"
                                | "ownership"
                                | "reconciliation"
                        )
                        && matches!(
                            outcome,
                            "applied"
                                | "write_conflict"
                                | "stale_fence"
                                | "superseded"
                                | "unknown"
                                | "other"
                        )
                        && cas_labels.insert((worker, outcome)),
                    "invalid_cas_series_identity",
                )?;
                let count = metric.delta()?;
                cas = Some(cas.unwrap_or(ZERO).add(count)?);
                if outcome == "write_conflict" {
                    conflicts = conflicts.add(count)?;
                }
            }
            "cma_relay_poke_attempts_total" => {
                require(
                    metric.unit == Unit::Count
                        && metric.labels.is_empty()
                        && relay_attempts.is_none(),
                    "invalid_relay_attempt_series_identity",
                )?;
                relay_attempts = Some(metric.delta()?);
            }
            "cma_relay_poke_total" => {
                let result = present(metric.labels.get("result"), "relay_result_label")?.as_str();
                // The producer increments the attempt counter just before the
                // network send. Queue and receiver events have distinct labels.
                if matches!(
                    result,
                    "delivered" | "refused" | "network_error" | "network_timeout"
                ) {
                    require(
                        metric.unit == Unit::Count && relay_labels.insert(result),
                        "invalid_relay_outcome_series_identity",
                    )?;
                    let count = metric.delta()?;
                    relay_outcomes = Some(relay_outcomes.unwrap_or(ZERO).add(count)?);
                    if result != "delivered" {
                        relay_failures = relay_failures.add(count)?;
                    }
                }
            }
            _ => {}
        }
    }
    let cas = present(cas, "missing_replica_cas_series")?;
    let attempted = present(relay_attempts, "missing_replica_relay_attempt_series")?;
    let outcomes = relay_outcomes.unwrap_or(ZERO);
    if outcomes != attempted {
        return Err(CheckError::Blocked("incomplete_replica_relay_outcomes"));
    }
    Ok([cas, conflicts, attempted, relay_failures])
}
