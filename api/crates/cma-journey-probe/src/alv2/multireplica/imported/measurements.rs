//! Projected measurement and window checks against the verified source clocks.
use super::*;

pub(super) fn check_projected_measurements(
    directory: &Path,
    manifest: &Manifest,
    sample: &Sample,
    clocks: &[Clock],
    max_gap_ns: u128,
    observations: &Observations<'_>,
) -> Checked<()> {
    match observations {
        Observations::Readiness(_) => {}
        Observations::Mixed(_) => return Err(CheckError::Failed("incorrect_workload_evidence")),
        Observations::Idle(input) => {
            let metrics = check_window(
                directory,
                manifest,
                sample,
                clocks,
                input.window,
                input.max_gap_ns,
                max_gap_ns,
            )?;
            crate::alv2::multireplica::idle::validate_with_metrics(input, |replica, policy| {
                let process = replica.cpu_time.process;
                let cpu = unique_metric(
                    &metrics,
                    process,
                    "container_cpu_usage_seconds_total",
                    Unit::Seconds,
                )?
                .delta()?;
                crate::alv2::multireplica::metrics::idle_cpu(
                    cpu.lower,
                    input.window.upper_ns,
                    replica.approved_cpu_millicores,
                )?;
                if crate::alv2::multireplica::metrics::idle_cpu(
                    cpu.upper,
                    input.window.lower_ns,
                    replica.approved_cpu_millicores,
                )
                .is_err()
                {
                    return Err(CheckError::Blocked("uncertain_idle_cpu_percentage"));
                }
                for name in [
                    "cma_process_rss_bytes",
                    "container_memory_working_set_bytes",
                ] {
                    unique_metric(&metrics, process, name, Unit::Bytes)?.validate_memory(policy)?;
                }
                Ok(())
            })?;
        }
        Observations::Takeover(input) => {
            let measured = elapsed(
                present(sample.measurements.get("takeover"), "takeover_measurement")?,
                clocks,
            )?;
            require(
                measured.upper_ns <= 5 * SECOND,
                "takeover_over_five_seconds",
            )?;
            let confirmed = input.shard_recoveries.iter().flat_map(|shard| {
                shard.death_to_shard_confirmation.into_iter().chain(
                    shard
                        .receiver
                        .as_ref()
                        .map(|receiver| receiver.death_to_confirmation),
                )
            });
            let latest = confirmed.reduce(|a, b| Window {
                lower_ns: a.lower_ns.max(b.lower_ns),
                upper_ns: a.upper_ns.max(b.upper_ns),
            });
            require(
                Some(measured) == latest,
                "projected_takeover_disagrees_with_stamps",
            )?;
        }
    }
    Ok(())
}

pub(super) fn check_window(
    directory: &Path,
    manifest: &Manifest,
    sample: &Sample,
    clocks: &[Clock],
    projected: Window,
    projected_max_gap_ns: u64,
    planned_max_gap_ns: u128,
) -> Checked<Vec<MetricSeries>> {
    let measure = present(
        sample.measurements.get("window"),
        "workload_window_measurement",
    )?;
    let measured = elapsed(measure, clocks)?;
    require(
        measured == projected && u128::from(projected_max_gap_ns) == planned_max_gap_ns,
        "projected_workload_window_disagrees_with_plan",
    )?;
    read_metric_series(
        directory,
        manifest,
        sample,
        measure,
        clocks,
        projected_max_gap_ns,
    )
}

pub(super) fn unique_metric<'a>(
    metrics: &'a [MetricSeries],
    process: Process<'_>,
    name: &str,
    unit: Unit,
) -> Checked<&'a MetricSeries> {
    let mut matching = metrics
        .iter()
        .filter(|metric| metric.metric.as_str() == name && metric.process() == process);
    let raw = present(matching.next(), "missing_replica_metric_series")?;
    require(
        matching.next().is_none() && raw.unit == unit,
        "ambiguous_or_mistyped_metric_series",
    )?;
    Ok(raw)
}
