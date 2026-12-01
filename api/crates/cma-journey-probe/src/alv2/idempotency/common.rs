//! Adapter for the shared case catalog and the independently imported record.
use super::{conformance_cases, validate, Case, Issue, TrialContext, Verdict};
use crate::alv2::{
    evidence::{sample_latency, Error, Result},
    reconcile::scope_complete,
    types::{
        AttemptOutcome, CaseClass, CaseContext, CaseSpec, Clock, Execution, FactValue, FaultKind,
        FaultStatus, Manifest, ModelMode, OperationResult, Row, Sample, Source,
        Verdict as RecordVerdict,
    },
};
use std::collections::BTreeSet;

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
    if case.class == CaseClass::Realism {
        return Ok(());
    }
    let projection = projection.ok_or(Issue::Missing("independent_conformance_observations"))?;
    require(
        projection.scope == result.sample.sample_id.as_str(),
        "projection_sample_scope",
    )?;
    let variant = conformance_cases()
        .into_iter()
        .find(|candidate| candidate.variant() == case.variant)
        .ok_or(Issue::Contradiction("case_variant"))?;
    let computed = validate(variant, projection)?;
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
        // The shared runner preserves the model activity receipt independently
        // of deterministic byte comparison.
        return if sample.attempts.iter().any(|attempt| {
            attempt.outcome == AttemptOutcome::Response
                && attempt.receipt_sha256.is_some()
                && attempt
                    .http_status
                    .is_some_and(|status| (200..300).contains(&status))
        }) {
            Ok(())
        } else {
            Err(Issue::Missing("real_model_receipt"))
        };
    }
    let clocks: Vec<Clock> = manifest
        .clocks
        .iter()
        .chain(&sample.observed_clocks)
        .cloned()
        .collect();
    match case.row {
        Row::Row831 => {
            verify_submissions(sample)?;
            timing(sample, &clocks, "e2e", None, Source::Runner)
        }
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

fn verify_submissions(sample: &Sample) -> Verdict<()> {
    let original = sample
        .subjects
        .iter()
        .find_map(|subject| subject.original_request_sha256.as_ref())
        .ok_or(Issue::Missing("original_request"))?;
    let mut replicas = BTreeSet::new();
    let mut mismatch = 0;
    let mut admitted = 0;
    let mut key = None;
    for attempt in &sample.attempts {
        let observed_key = attempt
            .logical_key_sha256
            .as_ref()
            .ok_or(Issue::Missing("request_key"))?;
        require(
            *key.get_or_insert(observed_key) == observed_key,
            "request_key",
        )?;
        require(
            attempt.outcome == AttemptOutcome::Response && attempt.finished.is_some(),
            "public_response",
        )?;
        let input = attempt
            .request_sha256
            .as_ref()
            .ok_or(Issue::Missing("request_fingerprint"))?;
        if input == original {
            let replica = attempt
                .replica_ref
                .as_ref()
                .ok_or(Issue::Missing("serving_replica"))?;
            require(
                attempt
                    .http_status
                    .is_some_and(|code| (200..300).contains(&code))
                    && attempt.receipt_sha256.is_some(),
                "same_request_receipt",
            )?;
            replicas.insert(replica);
            admitted += 1;
        } else if attempt.http_status == Some(422) && attempt.receipt_sha256.is_none() {
            mismatch += 1;
        } else {
            return Err(Issue::Contradiction("changed_request_classification"));
        }
    }
    // A producer can also record terminal replays as attempts. Check the
    // mandatory parallel population via its independently scoped subjects.
    let submissions = sample
        .facts
        .get("legal_submission_count")
        .ok_or(Issue::Missing("legal_submission_count"))?;
    let FactValue::Int(reported) = submissions.value else {
        return Err(Issue::Contradiction("legal_submission_count"));
    };
    require(
        reported.get() == 20 && admitted >= 20 && replicas.len() == 3 && mismatch == 1,
        "public_conformance_population",
    )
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
    if case.class == CaseClass::Realism {
        return validate_imported(manifest, case, result, None);
    }
    let bytes = super::read_projection(evidence_dir, result)?;
    let trial = super::project_trial(result, &bytes)?;
    validate_imported(manifest, case, result, Some(&trial))
}
