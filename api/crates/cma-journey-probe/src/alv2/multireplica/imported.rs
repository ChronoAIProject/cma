use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use super::super::{
    evidence::{sample_latency, verify_artifact, Error, EvidenceBundle},
    reconcile::scope_complete,
    types::{
        Artifact, AttemptOutcome, CaseClass, CaseSpec, Clock, Execution, FaultStatus, ImageRole,
        Manifest, Measure, ModelMode, OperationResult, Sample, Stamp, Verdict,
    },
};
use super::{
    matches_plan,
    metric_artifact::{read_metric_series, CounterDelta, MetricSeries, Unit},
    metrics::Window,
    mixed, present, readiness, require, takeover, validate, CheckError, Checked, Observations,
    Process, SECOND, WORKLOADS,
};

/// Source observations normalized from verified artifacts for this primary sample.
pub(crate) struct Projection<'a> {
    pub(crate) sample_id: &'a str,
    pub(crate) observations: Observations<'a>,
}

/// Validate a result from the shared evidence reader. Workload cases require
/// the operator and client source projection, including its individual members.
pub(crate) fn validate_imported(
    directory: &Path,
    manifest: &Manifest,
    case: &CaseSpec,
    result: &OperationResult,
    projection: Option<Projection<'_>>,
) -> Checked<()> {
    let sample = &result.sample;
    let planned = present(
        manifest
            .cases
            .iter()
            .find(|plan| plan.case_id == sample.case_id),
        "multi_replica_case_plan",
    )?;
    require(
        matches_plan(case, planned)
            && sample.run_id == manifest.run_id
            && sample.schema_version == manifest.schema_version
            && sample.row == planned.row_id
            && sample.variant == planned.variant
            && sample.class == planned.class
            && sample.population == planned.population
            && sample.fixture_id == planned.fixture_id,
        "multi_replica_sample_scope",
    )?;
    match sample.execution {
        Execution::Completed => {}
        Execution::Failed | Execution::Timeout => {
            return Err(CheckError::Failed("multi_replica_execution"));
        }
        Execution::NotStarted | Execution::Skipped | Execution::Unknown => {
            return Err(CheckError::Blocked("multi_replica_execution"));
        }
    }
    match scope_complete(sample, &result.reconciliation, &[]).verdict {
        Verdict::Pass => {}
        Verdict::Fail => return Err(CheckError::Failed("multi_replica_reconciliation")),
        Verdict::Blocked => return Err(CheckError::Blocked("multi_replica_reconciliation")),
    }
    for &kind in case.expected_fault_kinds {
        if !result.faults.iter().any(|fault| {
            fault.kind == kind
                && fault.status == FaultStatus::Observed
                && fault.observed.is_some()
                && fault.operator_ref == manifest.operator_ref
                && fault.fixture_ref == sample.fixture_id
                && !fault.evidence_refs.is_empty()
        }) {
            return Err(CheckError::Blocked("multi_replica_operator_witness"));
        }
    }
    let bundle = EvidenceBundle::read(directory).map_err(import_error)?;
    require(
        &bundle.manifest == manifest,
        "workload_bundle_manifest_disagreement",
    )?;
    let imported = present(
        bundle.case_result(&sample.case_id),
        "missing_imported_workload",
    )?;
    require(
        imported.sample == result.sample
            && imported.faults == result.faults
            && imported.reconciliation == result.reconciliation,
        "workload_bundle_case_disagreement",
    )?;
    if case.class == CaseClass::Realism {
        return validate_realism(manifest, sample);
    }
    let workload = WORKLOADS
        .into_iter()
        .find(|workload| workload.variant() == case.variant)
        .ok_or(CheckError::Failed("unknown_multi_replica_workload"))?;
    let clocks = clocks(&manifest.clocks, &sample.observed_clocks)?;
    let gap = u64::try_from(planned.max_observation_gap_ns.get())
        .map_err(|_| CheckError::Failed("workload_observation_gap_range"))?;
    if workload == super::Workload::Mixed50 {
        check_policy(directory, &manifest.policy.cpu_basis_approval)?;
        check_policy(directory, &manifest.policy.cas_conflict_policy_ref)?;
        let comparison = match projection {
            Some(Projection {
                sample_id,
                observations: Observations::Mixed(input),
            }) if sample_id == sample.sample_id.as_str() => Some(input),
            Some(_) => return Err(CheckError::Failed("multi_replica_projection_scope")),
            None => None,
        };
        return check_mixed_group(
            directory,
            &bundle,
            case,
            &imported,
            gap,
            comparison.as_ref(),
        );
    }
    if let Some(projection) = projection {
        require(
            projection.sample_id == sample.sample_id.as_str(),
            "multi_replica_projection_scope",
        )?;
        return check_workload(
            directory,
            manifest,
            &imported,
            &clocks,
            gap,
            workload,
            projection.observations,
        );
    }
    super::projection::read(directory, manifest, sample, workload)?.with(|observations| {
        check_workload(
            directory,
            manifest,
            &imported,
            &clocks,
            gap,
            workload,
            observations,
        )
    })
}

fn check_workload(
    directory: &Path,
    manifest: &Manifest,
    result: &OperationResult,
    clocks: &[Clock],
    gap: u64,
    workload: super::Workload,
    observations: Observations<'_>,
) -> Checked<()> {
    check_candidate(directory, manifest, &observations)?;
    match &observations {
        Observations::Readiness(input) => {
            readiness::recorded::verify(directory, result, clocks, workload, input)?
        }
        Observations::Takeover(input) => takeover::recorded::verify(result, clocks, input)?,
        Observations::Idle(input) => super::idle::recorded::verify(result, clocks, input)?,
        Observations::Mixed(_) => return Err(CheckError::Failed("incorrect_workload_evidence")),
    }
    check_projected_measurements(
        directory,
        manifest,
        &result.sample,
        clocks,
        u128::from(gap),
        &observations,
    )?;
    match observations {
        Observations::Idle(_) if workload == super::Workload::Idle100 => Ok(()),
        observations => validate(workload, observations),
    }
}

pub(crate) fn validate_bundle_case(
    directory: &Path,
    manifest: &Manifest,
    case: &CaseSpec,
    result: &OperationResult,
) -> Checked<()> {
    validate_imported(directory, manifest, case, result, None)
}

fn import_error(error: Error) -> CheckError {
    match error {
        Error::Io(std::io::ErrorKind::NotFound) => {
            CheckError::Blocked("missing_workload_source_artifact")
        }
        Error::Invalid("unresolved source locator") | Error::Invalid("unknown clock") => {
            CheckError::Blocked("missing_workload_source_observation")
        }
        _ => CheckError::Failed("invalid_workload_source_artifact"),
    }
}

fn check_mixed_group(
    directory: &Path,
    bundle: &EvidenceBundle,
    case: &CaseSpec,
    primary: &OperationResult,
    gap: u64,
    input: Option<&mixed::Evidence<'_>>,
) -> Checked<()> {
    use super::recorded as source;
    let manifest = &bundle.manifest;
    let fingerprint = |record: &OperationResult| -> Checked<_> {
        let fact = source::fact(
            &record.sample.facts,
            "mixed_fixture_settings",
            &[super::super::types::Source::Operator],
        )?;
        Ok(fact.value.clone())
    };
    let expected_settings = fingerprint(primary)?;
    let primary_plan = present(
        manifest
            .cases
            .iter()
            .find(|plan| plan.case_id == primary.sample.case_id),
        "mixed_case_plan",
    )?;
    let mut records = Vec::new();
    for plan in manifest
        .cases
        .iter()
        .filter(|plan| matches_plan(case, plan) && plan.population == primary_plan.population)
    {
        let result = present(
            bundle.case_result(&plan.case_id),
            "missing_planned_mixed_trial",
        )?;
        require(
            plan.max_observation_gap_ns == primary_plan.max_observation_gap_ns
                && fingerprint(&result)? == expected_settings,
            "mixed_trial_settings_disagreement",
        )?;
        match result.sample.execution {
            Execution::Completed => {}
            Execution::Failed | Execution::Timeout => {
                return Err(CheckError::Failed("failed_mixed_trial"))
            }
            _ => return Err(CheckError::Blocked("unobserved_mixed_trial")),
        }
        match scope_complete(&result.sample, &result.reconciliation, &[]).verdict {
            Verdict::Pass => {}
            Verdict::Fail => return Err(CheckError::Failed("mixed_trial_reconciliation")),
            Verdict::Blocked => return Err(CheckError::Blocked("mixed_trial_reconciliation")),
        }
        records.push(result);
    }
    if records.len() < 3 {
        return Err(CheckError::Blocked("incomplete_mixed_trial_group"));
    }
    let mut trials = Vec::new();
    for result in &records {
        let sample = &result.sample;
        let clocks = clocks(&manifest.clocks, &sample.observed_clocks)?;
        let window = present(
            sample.measurements.get("window"),
            "workload_window_measurement",
        )?;
        let ready = mixed::recorded::ready_processes(sample)?;
        let trial = mixed::recorded::observe(result, &clocks, window, &ready, gap)?;
        let comparison = input.filter(|_| sample.sample_id == primary.sample.sample_id);
        if let Some(input) = comparison {
            require(
                input.cpu_basis_approved
                    && input.cas_numerator_approved
                    && input.max_gap_ns == gap
                    && input.window == elapsed(window, &clocks)?
                    && u128::from(input.metric_duration_ns) == window.value.get()
                    && input.ready.iter().copied().collect::<BTreeSet<_>>()
                        == ready.iter().copied().collect(),
                "mixed_projection_window_or_replica_disagreement",
            )?;
            mixed::recorded::match_projection(&trial, input)?;
        }
        let series = read_metric_series(directory, manifest, sample, window, &clocks, gap)?;
        verify_mixed_metrics(manifest, &series, &ready, comparison)?;
        trials.push(trial);
    }
    mixed::recorded::validate_populations(&trials, input.map_or(&[], |input| input.samples))
}

fn check_candidate(
    directory: &Path,
    manifest: &Manifest,
    projection: &Observations<'_>,
) -> Checked<()> {
    let am = present(
        manifest
            .images
            .iter()
            .find(|image| image.role == ImageRole::Am),
        "workload_candidate_am_image",
    )?;
    match projection {
        Observations::Readiness(input) => require(
            input.candidate_am_image == am.digest.as_str(),
            "readiness_candidate_image_mismatch",
        ),
        Observations::Mixed(_) => return Err(CheckError::Failed("incorrect_workload_evidence")),
        Observations::Idle(input) => {
            check_policy(directory, &manifest.policy.cpu_basis_approval)?;
            check_policy(directory, &manifest.policy.memory_policy_approval)?;
            let memory = present(input.memory_policy, "missing_memory_policy_approval")?;
            require(
                memory.growth_limit_bps == manifest.policy.memory_growth_limit_bps.get()
                    && memory.slope_limit_bytes_per_hour
                        == manifest.policy.memory_slope_limit_bytes_per_hour.get(),
                "projected_memory_policy_disagrees_with_plan",
            )?;
            for replica in input.replicas {
                check_capacity(
                    manifest,
                    replica.cpu_time.process,
                    replica.approved_cpu_millicores,
                )?;
            }
            Ok(())
        }
        Observations::Takeover(_) => Ok(()),
    }
}

fn check_capacity(manifest: &Manifest, process: Process<'_>, millicores: u32) -> Checked<()> {
    let replica = present(
        manifest.replicas.iter().find(|replica| {
            replica.r#ref.as_str() == process.replica
                && replica.process_ref.as_str() == process.incarnation
        }),
        "workload_replica_capacity",
    )?;
    require(
        replica.cpu_capacity_millicores.get() == u64::from(millicores),
        "projected_cpu_capacity_disagrees_with_plan",
    )
}

fn check_policy(directory: &Path, artifact: &Artifact) -> Checked<()> {
    verify_artifact(directory, artifact).map_err(|error| match error {
        Error::Io(std::io::ErrorKind::NotFound) => CheckError::Blocked("missing_workload_policy"),
        _ => CheckError::Failed("invalid_workload_policy_artifact"),
    })
}

fn validate_realism(manifest: &Manifest, sample: &Sample) -> Checked<()> {
    let fixture = present(
        manifest
            .fixtures
            .iter()
            .find(|item| item.fixture_id == sample.fixture_id),
        "multi_replica_realism_fixture",
    )?;
    require(
        fixture.model_mode == ModelMode::Live,
        "multi_replica_realism_model",
    )?;
    if !sample.attempts.iter().any(|attempt| {
        attempt.outcome == AttemptOutcome::Response
            && attempt.finished.is_some()
            && attempt.receipt_sha256.is_some()
            && attempt
                .http_status
                .is_some_and(|status| (200..300).contains(&status))
    }) {
        return Err(CheckError::Blocked("multi_replica_realism_receipt"));
    }
    Ok(())
}

pub(super) fn clocks(declared: &[Clock], observed: &[Clock]) -> Checked<Vec<Clock>> {
    let mut clocks = BTreeMap::new();
    for clock in declared.iter().chain(observed) {
        if let Some(previous) = clocks.insert(&clock.id, clock) {
            require(previous == clock, "conflicting_workload_clock")?;
        }
    }
    Ok(clocks.into_values().cloned().collect())
}

fn check_projected_measurements(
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
            super::idle::validate_with_metrics(input, |replica, policy| {
                let process = replica.cpu_time.process;
                let cpu = unique_metric(
                    &metrics,
                    process,
                    "container_cpu_usage_seconds_total",
                    Unit::Seconds,
                )?
                .delta()?;
                super::metrics::idle_cpu(
                    cpu.lower,
                    input.window.upper_ns,
                    replica.approved_cpu_millicores,
                )?;
                if super::metrics::idle_cpu(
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

fn check_window(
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

fn unique_metric<'a>(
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

const ZERO: CounterDelta = CounterDelta { lower: 0, upper: 0 };

fn verify_mixed_metrics(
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
        return super::metrics::equal_capacity_cpu_balance(&values);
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

fn mixed_counters(metrics: &[MetricSeries], process: Process<'_>) -> Checked<[CounterDelta; 4]> {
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

fn elapsed(measure: &Measure, clocks: &[Clock]) -> Checked<Window> {
    elapsed_between(&measure.start.at, &measure.end.at, clocks)
}

pub(super) fn elapsed_between(start: &Stamp, end: &Stamp, clocks: &[Clock]) -> Checked<Window> {
    let bounds = sample_latency(start, end, clocks).map_err(|error| match error {
        Error::Invalid("unknown clock") => CheckError::Blocked("missing_workload_clock"),
        _ => CheckError::Failed("invalid_workload_stamp"),
    })?;
    require(bounds.upper_ns >= 0, "reversed_workload_stamps")?;
    Ok(Window {
        lower_ns: bounds
            .lower_ns
            .try_into()
            .map_err(|_| CheckError::Blocked("unproved_workload_clock_order"))?,
        upper_ns: bounds
            .upper_ns
            .try_into()
            .map_err(|_| CheckError::Failed("workload_elapsed_out_of_range"))?,
    })
}
