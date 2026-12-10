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

mod measurements;
use measurements::*;

mod mixed_metrics;
use mixed_metrics::*;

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
        Observations::Mixed(_) => Err(CheckError::Failed("incorrect_workload_evidence")),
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
