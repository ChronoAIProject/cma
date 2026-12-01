//! Adapter for the shared case catalog and the independently imported record.
use super::{conformance_cases, validate, Case, Issue, PublicReplay, Trial, TrialContext, Verdict};
use crate::alv2::{
    evidence::{sample_latency, Error, Result},
    reconcile::scope_complete,
    types::{
        Attempt, AttemptOutcome, CaseClass, CaseContext, CaseSpec, Clock, Execution, FactValue,
        FaultKind, FaultStatus, Manifest, Measure, ModelMode, OperationResult, Row, Sample, Source,
        Subject, SubjectObservation, Verdict as RecordVerdict,
    },
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn cases() -> Vec<CaseSpec> {
    let cases = conformance_cases();
    let conformance = cases.map(|case| specification(case, CaseClass::Conformance));
    let realism = [
        Case::ReplayCreate,
        Case::RepositoryReceipt,
        Case::LocalSlotRelease,
        Case::StaleAuthorityPause,
        Case::SseResume,
    ]
    .map(|case| specification(case, CaseClass::Realism));
    conformance.into_iter().chain(realism).collect()
}

fn specification(case: Case, class: CaseClass) -> CaseSpec {
    use Case::*;
    use FaultKind::*;
    let row = match case {
        ReplayCreate | ReplayMessage => Row::Row831,
        RepositoryReceipt | SessionReceipt => Row::Row832,
        LocalSlotRelease | CredentialRetirement | DelayedCredentialRetirement => Row::Row833,
        StaleAuthorityPause | StaleAuthorityRetire => Row::Row834,
        SseResume => Row::Row835,
    };
    let expected_fault_kinds: &'static [FaultKind] = if class == CaseClass::Realism {
        &[]
    } else {
        match case {
            ReplayCreate | ReplayMessage => &[OtherApproved],
            RepositoryReceipt | SessionReceipt => &[RuntimeResponseUncertain],
            LocalSlotRelease | CredentialRetirement => &[OutboxCompensationReplay],
            DelayedCredentialRetirement => &[IssuerDelayed],
            StaleAuthorityPause | StaleAuthorityRetire => &[RuntimeAuthorityConformance],
            SseResume => &[StreamReconnectDrain],
        }
    };
    CaseSpec {
        row,
        variant: case.variant(),
        population: case.variant(),
        class,
        expected_fault_kinds,
    }
}

pub(crate) fn run(case: &CaseSpec, context: &CaseContext<'_>) -> Result<OperationResult> {
    let planned = context.case;
    if case.row != planned.row_id
        || case.class != planned.class
        || case.variant != planned.variant.as_str()
        || case.expected_fault_kinds != planned.expected_fault_kinds.as_slice()
    {
        return Err(Error::Invalid("8.3 case plan mismatch"));
    }
    // Preserve the original evidence for offline validation, including failed
    // and incomplete attempts. The operator's provisional ok is never a verdict.
    context.observe()
}

/// A passing conformance result requires a projection of authenticated source
/// records in addition to the primary sample. The primary sample alone cannot
/// establish effect counts, physical finality or terminal receipt identity.
pub(crate) fn validate_imported(
    manifest: &Manifest,
    case: &CaseSpec,
    result: &OperationResult,
    projection: Option<&TrialContext<'_>>,
) -> Verdict<()> {
    validate_common(manifest, case, result)?;
    let realism = case.class == CaseClass::Realism;
    let projection = projection.ok_or(Issue::Missing("independent_conformance_observations"))?;
    require(
        projection.scope == result.sample.sample_id.as_str(),
        "projection_sample_scope",
    )?;
    let variant = conformance_cases()
        .into_iter()
        .find(|candidate| candidate.variant() == case.variant)
        .ok_or(Issue::Contradiction("case_variant"))?;
    if let Trial::Public(replay) = &projection.trial {
        verify_submissions(&result.sample.attempts, &result.sample.subjects, replay)?;
    }
    if let Trial::Streaming(stream) = &projection.trial {
        verify_reconnects(
            &result.sample.measurements,
            &result.sample.subject_observations,
            &stream.reconnects,
        )?;
    }
    if realism {
        verify_real_model(manifest, &result.sample, projection)?;
    }
    let computed = validate(variant, projection, realism)?;
    let facts = computed
        .as_object()
        .ok_or(Issue::Contradiction("conformance_facts"))?;
    for (key, value) in facts {
        let claimed = result
            .sample
            .facts
            .get(key)
            .ok_or(Issue::Missing("conformance_fact"))?;
        let projected = serde_json::to_value(&claimed.value)
            .map_err(|_| Issue::Contradiction("conformance_fact"))?;
        require(&projected == value, "conformance_fact_disagreement")?;
    }
    Ok(())
}

fn validate_common(manifest: &Manifest, case: &CaseSpec, result: &OperationResult) -> Verdict<()> {
    let sample = &result.sample;
    require(
        sample.row == case.row
            && sample.variant.as_str() == case.variant
            && sample.class == case.class,
        "case_variant",
    )?;
    match sample.execution {
        Execution::Completed => {}
        Execution::NotStarted | Execution::Skipped | Execution::Unknown => {
            return Err(Issue::Missing("execution"));
        }
        Execution::Failed | Execution::Timeout => return Err(Issue::Contradiction("execution")),
    }
    match scope_complete(sample, &result.reconciliation, &[]).verdict {
        RecordVerdict::Pass => {}
        RecordVerdict::Blocked => return Err(Issue::Missing("five_authority_reconciliation")),
        RecordVerdict::Fail => return Err(Issue::Contradiction("five_authority_reconciliation")),
    }
    for kind in case.expected_fault_kinds {
        if !result.faults.iter().any(|fault| {
            fault.kind == *kind
                && fault.status == FaultStatus::Observed
                && fault.observed.is_some()
                && fault.fixture_ref == sample.fixture_id
                && !fault.evidence_refs.is_empty()
        }) {
            return Err(Issue::Missing("controlled_fixture"));
        }
    }
    if case.class == CaseClass::Realism {
        let fixture = manifest
            .fixtures
            .iter()
            .find(|fixture| fixture.fixture_id == sample.fixture_id)
            .ok_or(Issue::Missing("real_model_fixture"))?;
        require(fixture.model_mode == ModelMode::Live, "real_model_fixture")?;
    }
    let clocks: Vec<Clock> = manifest
        .clocks
        .iter()
        .chain(&sample.observed_clocks)
        .cloned()
        .collect();
    match case.row {
        Row::Row831 => timing(sample, &clocks, "e2e", None, Source::Runner),
        Row::Row832 => timing(
            sample,
            &clocks,
            "checkpoint",
            Some(15_000_000),
            Source::Runtime,
        ),
        Row::Row833 if case.variant == "delayed_credential_retirement" => {
            let elapsed = timing_value(sample, &clocks, "observed_delay", Source::Operator)?;
            require(elapsed.lower_ns >= 3_000_000_000, "observed_delay")
        }
        Row::Row833 | Row::Row834 => timing(sample, &clocks, "e2e", None, Source::Runner),
        Row::Row835 => {
            for index in 1..=5 {
                timing(
                    sample,
                    &clocks,
                    &format!("resume_{index}"),
                    Some(300_000_000),
                    Source::Runner,
                )?;
                timing(
                    sample,
                    &clocks,
                    &format!("gap_{index}"),
                    None,
                    Source::Runner,
                )?;
            }
            Ok(())
        }
        _ => Err(Issue::Contradiction("case_row")),
    }
}

pub(super) fn verify_real_model(
    manifest: &Manifest,
    sample: &Sample,
    projection: &TrialContext<'_>,
) -> Verdict<()> {
    use super::Source as ProjectionSource;
    let activity = projection
        .model
        .as_ref()
        .ok_or(Issue::Missing("live_model_activity"))?;
    activity
        .started
        .require(projection.scope, ProjectionSource::Runtime)?;
    activity
        .output
        .require(projection.scope, ProjectionSource::Runtime)?;
    activity
        .terminal
        .require(projection.scope, ProjectionSource::Mongo)?;
    let fixture = manifest
        .fixtures
        .iter()
        .find(|fixture| fixture.fixture_id == sample.fixture_id)
        .ok_or(Issue::Missing("real_model_fixture"))?;
    require(
        fixture.model_mode == ModelMode::Live
            && fixture.provider_ref.as_ref().map(|id| id.as_str()) == Some(activity.provider),
        "live_model_provider",
    )?;
    let subject = sample
        .subjects
        .iter()
        .find(|subject| subject.subject_ref.as_str() == activity.subject)
        .ok_or(Issue::Missing("live_model_subject"))?;
    require(
        subject.operation_ref.as_ref().map(|id| id.as_str()) == Some(activity.operation)
            && activity.turn > 0,
        "live_model_turn",
    )?;
    let observed = sample
        .subject_observations
        .iter()
        .find(|entry| entry.subject_ref == subject.subject_ref)
        .ok_or(Issue::Missing("live_model_observation"))?;
    let start = observed
        .events
        .get("first_prompt_started")
        .ok_or(Issue::Missing("first_prompt_started"))?;
    let output = observed
        .events
        .get("model_output")
        .ok_or(Issue::Missing("model_output"))?;
    let terminal = observed
        .events
        .get("terminal")
        .ok_or(Issue::Missing("model_terminal"))?;
    let clocks: Vec<_> = manifest
        .clocks
        .iter()
        .chain(&sample.observed_clocks)
        .cloned()
        .collect();
    require(
        [
            (activity.started, start),
            (activity.output, output),
            (activity.terminal, terminal),
        ]
        .into_iter()
        .all(|(reference, event)| super::projection::matches_reference(reference, &event.witness))
            && sample_latency(&start.at, &output.at, &clocks)
                .is_ok_and(|duration| duration.lower_ns > 0)
            && sample_latency(&output.at, &terminal.at, &clocks)
                .is_ok_and(|duration| duration.lower_ns > 0)
            && observed.facts.get("terminal_state").is_some_and(|fact| {
                fact.witness == terminal.witness
                    && matches!(&fact.value, FactValue::Id(state) if state.as_str() == "completed")
            })
            && observed.facts.get("turn_id").is_some_and(|fact| {
                fact.witness == terminal.witness && fact_u64(&fact.value) == Some(activity.turn)
            })
            && observed
                .facts
                .get("model_output_bytes")
                .is_some_and(|fact| {
                    fact.witness == output.witness
                        && fact_u64(&fact.value).is_some_and(|bytes| bytes > 0)
                }),
        "live_model_activity_or_completion",
    )?;
    if let Trial::Streaming(stream) = &projection.trial {
        require(
            stream.operation == activity.operation
                && stream.turn == activity.turn
                && stream.agent == subject.resource_ref.as_str(),
            "live_model_resumed_turn",
        )?;
    }
    Ok(())
}

pub(super) fn verify_reconnects(
    measurements: &BTreeMap<String, Measure>,
    observations: &[SubjectObservation],
    reconnects: &[super::Reconnect<'_>],
) -> Verdict<()> {
    for (index, reconnect) in reconnects.iter().enumerate() {
        let observation = observations
            .iter()
            .find(|entry| entry.subject_ref.as_str() == reconnect.connection)
            .ok_or(Issue::Missing("reconnect_observation"))?;
        let disconnect = observation
            .events
            .get("disconnect")
            .ok_or(Issue::Missing("disconnect"))?;
        let started = observation
            .events
            .get("reconnect_started")
            .ok_or(Issue::Missing("reconnect_started"))?;
        let first = observation
            .events
            .get("first_next_event")
            .ok_or(Issue::Missing("first_next_event"))?;
        let resume = measurements
            .get(&format!("resume_{}", index + 1))
            .ok_or(Issue::Missing("reconnect_measurement"))?;
        let gap = measurements
            .get(&format!("gap_{}", index + 1))
            .ok_or(Issue::Missing("gap_measurement"))?;
        require(
            resume.start == *started
                && resume.end == *first
                && gap.start == *disconnect
                && gap.end == *first
                && [
                    (&reconnect.gap.start, disconnect),
                    (&reconnect.resume.start, started),
                    (&reconnect.resume.end, first),
                    (&reconnect.gap.end, first),
                ]
                .into_iter()
                .all(|(counter, event)| {
                    super::projection::matches_reference(counter.witness, &event.witness)
                        && event.at.clock_id.as_str() == counter.clock_id
                        && event
                            .at
                            .mono_ns
                            .is_some_and(|value| value.get() == u128::from(counter.ticks_ns))
                })
                && observation
                    .facts
                    .get("last_committed_cursor")
                    .is_some_and(|fact| {
                        fact.witness == disconnect.witness
                            && fact_u64(&fact.value) == Some(reconnect.before)
                    })
                && observation
                    .facts
                    .get("first_received_cursor")
                    .is_some_and(|fact| {
                        fact.witness == first.witness
                            && fact_u64(&fact.value) == Some(reconnect.after)
                    }),
            "reconnect_measurement_binding",
        )?;
    }
    Ok(())
}

fn fact_u64(value: &FactValue) -> Option<u64> {
    match value {
        FactValue::Int(value) => u64::try_from(value.get()).ok(),
        FactValue::Id(value) => value.as_str().parse().ok(),
        _ => None,
    }
}

pub(super) fn verify_submissions(
    attempts: &[Attempt],
    subjects: &[Subject],
    replay: &PublicReplay<'_>,
) -> Verdict<()> {
    let mut matched = BTreeSet::new();
    let terminal = replay.durable_terminal.value;
    for projected in replay
        .same_request
        .iter()
        .chain(std::iter::once(&replay.changed_request))
        .chain(&replay.terminal_reads)
    {
        let mut matching = attempts
            .iter()
            .filter(|attempt| attempt.attempt_id.as_str() == projected.attempt);
        let canonical = matching
            .next()
            .ok_or(Issue::Missing("projected_public_attempt"))?;
        let subject = subjects
            .iter()
            .find(|subject| subject.subject_ref == canonical.subject_ref)
            .ok_or(Issue::Missing("public_attempt_subject"))?;
        let original = subject
            .original_request_sha256
            .as_ref()
            .ok_or(Issue::Missing("original_request"))?;
        let response = &projected.response.value;
        require(
            matched.insert(projected.attempt)
                && matching.next().is_none()
                && canonical.outcome == AttemptOutcome::Response
                && canonical.finished.is_some()
                && canonical.replica_ref.as_ref().map(|id| id.as_str())
                    == Some(projected.served_by.value)
                && canonical
                    .logical_key_sha256
                    .as_ref()
                    .map(|sha| sha.as_str())
                    == Some(projected.key)
                && canonical.request_sha256.as_ref().map(|sha| sha.as_str())
                    == Some(projected.request_sha256)
                && canonical.http_status == Some(response.status)
                && canonical.receipt_sha256.as_ref().map(|sha| sha.as_str())
                    == response.receipt_sha256
                && super::projection::matches_reference(
                    projected.response.evidence,
                    &canonical.witness,
                ),
            "public_attempt_binding",
        )?;
        require(
            subject.operation_ref.as_ref().map(|id| id.as_str()) == Some(terminal.operation)
                && subject.resource_ref.as_str() == terminal.resource
                && if response.status == 422 {
                    original.as_str() != projected.request_sha256
                        && canonical.resource_refs.is_empty()
                } else {
                    original.as_str() == projected.request_sha256
                        && canonical.resource_refs.contains(&subject.resource_ref)
                },
            "public_attempt_original_subject",
        )?;
    }
    require(matched.len() == attempts.len(), "public_attempt_coverage")
}

fn timing(
    sample: &Sample,
    clocks: &[Clock],
    key: &str,
    limit: Option<i128>,
    source: Source,
) -> Verdict<()> {
    let elapsed = timing_value(sample, clocks, key, source)?;
    require(
        limit.is_none_or(|limit| elapsed.upper_ns <= limit),
        "timing_limit",
    )
}

fn timing_value(
    sample: &Sample,
    clocks: &[Clock],
    key: &str,
    source: Source,
) -> Verdict<crate::alv2::evidence::Elapsed> {
    let measure = sample
        .measurements
        .get(key)
        .ok_or(Issue::Missing("measurement"))?;
    require(
        measure.witness.source == source
            && measure.start.witness.source == source
            && measure.end.witness.source == source,
        "measurement_source",
    )?;
    if source == Source::Runtime {
        require(
            measure.start.at.clock_id == measure.end.at.clock_id
                && measure.start.at.mono_ns.is_some()
                && measure.end.at.mono_ns.is_some(),
            "runtime_checkpoint_clock",
        )?;
    }
    let elapsed = sample_latency(&measure.start.at, &measure.end.at, clocks)
        .map_err(|_| Issue::Contradiction("measurement_clock"))?;
    if elapsed.lower_ns < 0 {
        return Err(Issue::Missing("measurement_order"));
    }
    require(
        u128::try_from(elapsed.upper_ns).ok() == Some(measure.value.get()),
        "measurement_value",
    )?;
    Ok(elapsed)
}

fn require(condition: bool, issue: &'static str) -> Verdict<()> {
    condition.then_some(()).ok_or(Issue::Contradiction(issue))
}

/// Assess the durable bundle through the same typed checks used by fixture tests.
pub(crate) fn validate_bundle_case(
    evidence_dir: &std::path::Path,
    manifest: &Manifest,
    case: &CaseSpec,
    result: &OperationResult,
) -> Verdict<()> {
    let bytes = super::read_projection(evidence_dir, result)?;
    let trial = super::project_trial(result, &bytes)?;
    validate_imported(manifest, case, result, Some(&trial))
}
