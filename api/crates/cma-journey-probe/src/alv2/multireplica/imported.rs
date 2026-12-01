use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use super::super::{
    evidence::{sample_latency, verify_artifact, Error},
    idempotency::{self, Issue, Trial},
    reconcile::scope_complete,
    types::{
        Artifact, AttemptOutcome, CaseClass, CaseSpec, Clock, Execution, FaultStatus, ImageRole,
        Manifest, Measure, ModelMode, OperationResult, Sample, Stamp, Verdict,
    },
};
use super::{
    matches_plan,
    metric_artifact::{read_metric_series, MetricSeries, Unit},
    metrics::{Series, Window},
    mixed::ReplicaMetrics,
    present, require, validate, CheckError, Checked, Observations, Process, SECOND, WORKLOADS,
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
    if case.class == CaseClass::Realism {
        return validate_realism(manifest, sample);
    }
    let workload = WORKLOADS
        .into_iter()
        .find(|workload| workload.variant() == case.variant)
        .ok_or(CheckError::Failed("unknown_multi_replica_workload"))?;
    let projection = present(projection, "independent_workload_observations")?;
    require(
        projection.sample_id == sample.sample_id.as_str(),
        "multi_replica_projection_scope",
    )?;
    if workload == super::Workload::Roll5k {
        let Observations::Readiness(input) = &projection.observations else {
            return Err(CheckError::Failed("incorrect_workload_evidence"));
        };
        check_rolling_stream(directory, result, input)?;
    }
    check_candidate(directory, manifest, &projection.observations)?;
    let clocks = clocks(&manifest.clocks, &sample.observed_clocks)?;
    check_projected_measurements(
        directory,
        sample,
        &clocks,
        planned.max_observation_gap_ns.get(),
        &projection.observations,
    )?;
    validate(workload, projection.observations)
}

fn check_rolling_stream(
    directory: &Path,
    result: &OperationResult,
    input: &super::readiness::Evidence<'_>,
) -> Checked<()> {
    let issue = |issue| match issue {
        Issue::Missing(reason) => CheckError::Blocked(reason),
        Issue::Contradiction(reason) => CheckError::Failed(reason),
    };
    let bytes = idempotency::read_projection(directory, result).map_err(issue)?;
    let projection = idempotency::project_trial(result, &bytes).map_err(issue)?;
    let Trial::Streaming(stream) = &projection.trial else {
        return Err(CheckError::Failed("rollout_projection_must_observe_stream"));
    };
    idempotency::observe_handoff(result.sample.sample_id.as_str(), stream).map_err(issue)?;
    let witness = &stream.handoff.value;
    require(
        input.handoffs.iter().any(|handoff| {
            handoff.turn.parse::<u64>() == Ok(witness.original_turn)
                && handoff.from.incarnation == witness.drained_replica
                && handoff.to.incarnation == witness.serving_replica
        }),
        "rollout_stream_disagrees_with_handoff",
    )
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
        Observations::Mixed(input) => {
            check_policy(directory, &manifest.policy.cpu_basis_approval)?;
            check_policy(directory, &manifest.policy.cas_conflict_policy_ref)?;
            for replica in input.replicas {
                check_capacity(
                    manifest,
                    replica.cpu_time.process,
                    replica.approved_cpu_millicores,
                )?;
            }
            Ok(())
        }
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
    sample: &Sample,
    clocks: &[Clock],
    max_gap_ns: u128,
    observations: &Observations<'_>,
) -> Checked<()> {
    match observations {
        Observations::Readiness(input) => {
            for process in input.ready {
                let observed = present(
                    sample.subjects.iter().find(|subject| {
                        subject.resource_ref.as_str() == process.process.incarnation
                    }),
                    "process_readiness_subject",
                )?;
                let readyz = sample
                    .subject_observations
                    .iter()
                    .find(|item| item.subject_ref == observed.subject_ref)
                    .and_then(|item| item.measurements.get("readyz"));
                let measured = elapsed(present(readyz, "readyz_measurement")?, clocks)?;
                require(
                    Some(measured) == process.first_readyz_200,
                    "projected_readyz_disagrees_with_stamps",
                )?;
            }
        }
        Observations::Mixed(input) => {
            let metrics = check_window(
                directory,
                sample,
                clocks,
                input.window,
                input.max_gap_ns,
                max_gap_ns,
            )?;
            for replica in input.replicas {
                match_raw_series(
                    &metrics,
                    "container_cpu_usage_seconds_total",
                    Unit::Seconds,
                    &replica.cpu_time,
                )?;
                match_mixed_counters(
                    &metrics,
                    replica,
                    input.metric_duration_ns,
                    input.max_gap_ns,
                )?;
            }
        }
        Observations::Idle(input) => {
            let metrics = check_window(
                directory,
                sample,
                clocks,
                input.window,
                input.max_gap_ns,
                max_gap_ns,
            )?;
            for replica in input.replicas {
                match_raw_series(
                    &metrics,
                    "container_cpu_usage_seconds_total",
                    Unit::Seconds,
                    &replica.cpu_time,
                )?;
                match_raw_series(
                    &metrics,
                    "cma_process_rss_bytes",
                    Unit::Bytes,
                    &replica.rss_bytes,
                )?;
                match_raw_series(
                    &metrics,
                    "container_memory_working_set_bytes",
                    Unit::Bytes,
                    &replica.working_set_bytes,
                )?;
            }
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
            for operation in input.operations {
                let observed = present(
                    sample
                        .subjects
                        .iter()
                        .find(|subject| subject.subject_ref.as_str() == operation.subject),
                    "takeover_operation_subject",
                )?;
                require(
                    observed
                        .operation_ref
                        .as_ref()
                        .is_some_and(|id| id.as_str() == operation.original_operation_id),
                    "takeover_operation_disagrees_with_subject",
                )?;
            }
        }
    }
    Ok(())
}

fn check_window(
    directory: &Path,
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
    read_metric_series(directory, sample, &measure.start.at, clocks)
}

fn match_raw_series(
    metrics: &[MetricSeries],
    name: &str,
    unit: Unit,
    projected: &Series<'_>,
) -> Checked<()> {
    let mut matching = metrics.iter().filter(|metric| {
        metric.metric.as_str() == name && metric.series().process == projected.process
    });
    let raw = present(matching.next(), "missing_replica_metric_series")?;
    require(
        matching.next().is_none() && raw.unit == unit && raw.series() == *projected,
        "projected_metric_series_disagrees_with_source",
    )
}

fn match_mixed_counters(
    metrics: &[MetricSeries],
    replica: &ReplicaMetrics<'_>,
    duration_ns: u64,
    max_gap_ns: u64,
) -> Checked<()> {
    let process = replica.cpu_time.process;
    let delta = |series: &Series<'_>| series.counter_delta(duration_ns, max_gap_ns);
    let mut cas = None::<u64>;
    let mut conflicts = 0_u64;
    let mut relay_attempts = None;
    let mut relay_outcomes = None::<u64>;
    let mut relay_failures = 0_u64;
    let add = |total: u64, value: u64| present(total.checked_add(value), "metric_counter_overflow");
    let mut cas_labels = BTreeSet::new();
    let mut relay_labels = BTreeSet::new();
    for metric in metrics {
        let series = metric.series();
        if series.process != process {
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
                let count = delta(&series)?;
                cas = Some(add(cas.unwrap_or_default(), count)?);
                if outcome == "write_conflict" {
                    conflicts = add(conflicts, count)?;
                }
            }
            "cma_relay_poke_attempts_total" => {
                require(
                    metric.unit == Unit::Count
                        && metric.labels.is_empty()
                        && relay_attempts.is_none(),
                    "invalid_relay_attempt_series_identity",
                )?;
                relay_attempts = Some(delta(&series)?);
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
                    let count = delta(&series)?;
                    relay_outcomes = Some(add(relay_outcomes.unwrap_or_default(), count)?);
                    if result != "delivered" {
                        relay_failures = add(relay_failures, count)?;
                    }
                }
            }
            _ => {}
        }
    }
    let cas = present(cas, "missing_replica_cas_series")?;
    let attempted = present(relay_attempts, "missing_replica_relay_attempt_series")?;
    if relay_outcomes.unwrap_or_default() != attempted {
        return Err(CheckError::Blocked("incomplete_replica_relay_outcomes"));
    }
    require(
        cas == delta(&replica.cas_attempts)?
            && conflicts == delta(&replica.cas_conflicts)?
            && attempted == delta(&replica.relay_attempts)?
            && relay_failures == delta(&replica.relay_failures)?,
        "projected_counter_disagrees_with_source",
    )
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
