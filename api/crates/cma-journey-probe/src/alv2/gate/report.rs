use super::{case_report, coverage, timing};
use crate::alv2::{
    config::validate_candidate,
    create::{self, CreationVariant},
    evidence::{self, Error, EvidenceBundle, Result},
    reconcile::combine,
    sandbox,
    types::{
        CaseClass, Check, CheckOperator, Execution, FactValue, Id, OperationResult, PlanCase,
        PreflightStatus, Purpose, Report, ReportCoverage, Row, RowReport, Sample, Verdict,
    },
    workspace_agent,
};
use std::{collections::BTreeMap, io::Write, path::Path};

pub(super) fn compute(root: &Path, bundle: &EvidenceBundle) -> Result<Report> {
    let samples: BTreeMap<_, _> = bundle
        .samples
        .iter()
        .map(|sample| (&sample.case_id, sample))
        .collect();
    let mut by_row = BTreeMap::<Row, Vec<&PlanCase>>::new();
    for case in &bundle.manifest.cases {
        by_row.entry(case.row_id).or_default().push(case);
    }
    if bundle.manifest.purpose == Purpose::FullGate {
        for row in coverage::ROW_IDS {
            by_row.entry(row).or_default();
        }
    }

    let rows: Vec<_> = by_row
        .iter()
        .map(|(&row, plans)| assess_row(root, bundle, &samples, row, plans))
        .collect();
    let mut global_checks = vec![missing("physical_gates"), missing("cleanup_witness")];
    if bundle.manifest.purpose == Purpose::RowDiagnostic {
        global_checks.push(missing("full_gate_coverage"));
    }
    global_checks.push(candidate(&bundle.manifest));
    global_checks.push(planned_coverage(&bundle.manifest));
    global_checks.extend(super::redlines::checks(&bundle.manifest));
    global_checks.sort_by(|left, right| left.check_id.cmp(&right.check_id));
    let verdict = combine(
        rows.iter()
            .map(|row| row.verdict)
            .chain(global_checks.iter().map(|check| check.verdict)),
    );
    let coverage = ReportCoverage {
        rows_required: timing::count(coverage::ROW_IDS.len()),
        rows_reported: timing::count(rows.len()),
        rows_passed: timing::count(
            rows.iter()
                .filter(|row| row.verdict == Verdict::Pass)
                .count(),
        ),
        rows_failed: timing::count(
            rows.iter()
                .filter(|row| row.verdict == Verdict::Fail)
                .count(),
        ),
        rows_blocked: timing::count(
            rows.iter()
                .filter(|row| row.verdict == Verdict::Blocked)
                .count(),
        ),
    };
    let mut report = Report {
        schema_version: bundle.manifest.schema_version,
        run_id: bundle.manifest.run_id.clone(),
        lane: bundle.manifest.lane,
        purpose: bundle.manifest.purpose,
        candidate_commit: bundle.manifest.candidate_commit.clone(),
        manifest_sha256: bundle.manifest_sha256.clone(),
        validator_sha256: evidence::digest(&std::fs::read(std::env::current_exe()?)?),
        rules_sha256: bundle.manifest.rules_sha256.clone(),
        input_digests: bundle.input_digests.clone(),
        coverage,
        global_verdict: verdict,
        global_checks,
        rows,
        cleanup_ref: None,
        review_payload_sha256: evidence::digest(b""),
        finished_utc: bundle
            .samples
            .iter()
            .map(|sample| &sample.utc)
            .max_by_key(|utc| utc.unix_ns())
            .unwrap_or(&bundle.manifest.started_utc)
            .clone(),
    };
    report.review_payload_sha256 = review_digest(&report)?;
    Ok(report)
}

fn planned_coverage(manifest: &crate::alv2::types::Manifest) -> Check {
    let mut check = missing("planned_case_coverage");
    let scope = match manifest.purpose {
        Purpose::FullGate => Some(super::Scope::All),
        Purpose::RowDiagnostic => manifest
            .cases
            .first()
            .map(|case| super::Scope::Row(coverage::requirement(case.row_id))),
    };
    let covered = scope
        .ok_or(coverage::Issue::InvalidScope)
        .and_then(|scope| coverage::validate(manifest, &scope, &coverage::registered_cases()));
    let (verdict, reason) = match covered {
        Ok(()) => (Verdict::Pass, "verified_case_plan"),
        Err(issue) => (issue.verdict(), issue.code()),
    };
    check.verdict = verdict;
    check.observed =
        (verdict != Verdict::Blocked).then_some(FactValue::Bool(verdict == Verdict::Pass));
    check.reason_code = timing::id(reason);
    check
}

fn assess_row(
    root: &Path,
    bundle: &EvidenceBundle,
    samples: &BTreeMap<&Id, &Sample>,
    row: Row,
    plan: &[&PlanCase],
) -> RowReport {
    let required = coverage::requirement(row);
    let mut checks = Vec::new();
    let mut populations = Vec::new();
    let mut failed = 0;
    let mut blocked = 0;
    let mut completed = 0;
    let mut realism = 0;
    for case in plan.iter().copied() {
        let result = bundle.case_result(&case.case_id);
        let case_verdict = result.as_ref().map_or(Verdict::Blocked, |result| {
            case_report::assess(root, &bundle.manifest, case, result, &mut checks)
        });
        failed += usize::from(case_verdict == Verdict::Fail);
        blocked += usize::from(case_verdict == Verdict::Blocked);
        completed += usize::from(
            result
                .as_ref()
                .is_some_and(|result| result.sample.execution == Execution::Completed),
        );
        realism += usize::from(
            case.class == crate::alv2::types::CaseClass::Realism && case_verdict == Verdict::Pass,
        );
        checks.push(Check {
            check_id: timing::id(format!("case.{}", case.case_id.as_str())),
            rule_ref: timing::id("case_evidence"),
            operator: CheckOperator::Complete,
            expected: Some(FactValue::Bool(true)),
            observed: (case_verdict != Verdict::Blocked)
                .then_some(FactValue::Bool(case_verdict == Verdict::Pass)),
            unit: None,
            verdict: case_verdict,
            reason_code: timing::id(match case_verdict {
                Verdict::Pass => "verified_case",
                Verdict::Fail => "case_failed",
                Verdict::Blocked => "case_evidence_incomplete",
            }),
            sample_ids: result
                .iter()
                .map(|result| result.sample.sample_id.clone())
                .collect(),
            evidence_refs: result
                .iter()
                .flat_map(|result| result.sample.raw_refs.iter().cloned())
                .collect(),
        });
    }

    if realism < super::catalog::MIN_REALISM_CASES {
        checks.push(missing("realism"));
    }
    for variant in required.variants {
        let mut groups = BTreeMap::new();
        for case in plan.iter().copied().filter(|case| {
            case.variant.as_str() == variant.name
                && coverage::matches_class(case.class, variant.class)
        }) {
            groups
                .entry(&case.population)
                .or_insert_with(Vec::new)
                .push((case, samples.get(&case.case_id).copied()));
        }
        if groups.is_empty() {
            checks.push(missing(&format!("population.{}", variant.name)));
        }
        for (population, plans) in groups {
            if plans.len() < variant.minimum_cases {
                checks.push(missing(&format!("count.{}", population.as_str())));
            }
            let warmups = plan
                .iter()
                .filter(|case| {
                    case.class == crate::alv2::types::CaseClass::Warmup
                        && &case.population == population
                })
                .count();
            for measure in variant.measurements {
                populations.push(timing::assess(
                    population,
                    measure,
                    &plans,
                    &bundle.manifest.clocks,
                    variant.minimum_cases,
                    warmups,
                ));
            }
        }
    }
    if matches!(row, Row::Row816 | Row::Row817 | Row::Row818 | Row::Row819) {
        for operation in required.replay_operations {
            let name = format!("operation_replay_{operation}");
            let trials: Vec<_> = plan
                .iter()
                .filter(|case| {
                    case.variant.as_str() == name && case.class == CaseClass::Conformance
                })
                .filter_map(|case| bundle.case_result(&case.case_id))
                .collect();
            checks.push(sandbox_replays(root, bundle, row, &name, &trials));
        }
    }
    if matches!(row, Row::Row811A | Row::Row811B) {
        let replay = if row == Row::Row811A {
            CreationVariant::ReplayWarmCreate
        } else {
            CreationVariant::ReplayColdCreate
        };
        let results = plan
            .iter()
            .filter(|case| case.variant.as_str() == replay.label())
            .filter_map(|case| bundle.case_result(&case.case_id))
            .collect::<Vec<_>>();
        let replay_checks =
            create::validate_creation_replays(root, &bundle.manifest.cases, &results);
        checks.extend(
            replay_checks
                .into_iter()
                .filter(|check| check.check_id.as_str() == replay.label()),
        );
    }
    if matches!(row, Row::Row812 | Row::Row813 | Row::Row814 | Row::Row815) {
        let results = plan
            .iter()
            .filter(|case| case.class == crate::alv2::types::CaseClass::Conformance)
            .filter_map(|case| bundle.case_result(&case.case_id))
            .collect::<Vec<_>>();
        for assessment in
            workspace_agent::assess_replays(root, &bundle.manifest.cases, &results, row)
        {
            let (verdict, reason) = match assessment.verdict {
                Ok(()) => (Verdict::Pass, "replay_verified"),
                Err(workspace_agent::Rejection::Missing(reason)) => (Verdict::Blocked, reason),
                Err(workspace_agent::Rejection::Contradicted(reason)) => (Verdict::Fail, reason),
            };
            let mut check = missing(assessment.variant);
            check.verdict = verdict;
            check.observed =
                (verdict != Verdict::Blocked).then_some(FactValue::Bool(verdict == Verdict::Pass));
            check.reason_code = timing::id(reason);
            check.sample_ids = assessment.sample_ids;
            check.evidence_refs = results
                .iter()
                .filter(|result| check.sample_ids.contains(&result.sample.sample_id))
                .flat_map(|result| result.sample.raw_refs.iter().cloned())
                .collect();
            checks.push(check);
        }
    }
    checks.sort_by(|a, b| a.check_id.cmp(&b.check_id));
    populations.sort_by(|a, b| (&a.population, &a.metric).cmp(&(&b.population, &b.metric)));
    let verdict = combine(
        checks
            .iter()
            .chain(populations.iter().flat_map(|p| &p.checks))
            .map(|check| check.verdict),
    );
    RowReport {
        row_id: row,
        verdict,
        planned_cases: timing::count(plan.len()),
        completed_cases: timing::count(completed),
        failed_cases: timing::count(failed),
        blocked_cases: timing::count(blocked),
        realism_pass_count: timing::count(realism),
        populations,
        checks,
    }
}

fn sandbox_replays(
    root: &Path,
    bundle: &EvidenceBundle,
    row: Row,
    variant: &str,
    trials: &[OperationResult],
) -> Check {
    let mut check = missing(variant);
    let definition = sandbox::definitions().iter().find(|case| {
        case.row == row && case.variant == variant && case.class == CaseClass::Conformance
    });
    let (verdict, reason) = match definition
        .and_then(|case| sandbox::replay_expectation(case).map(|expectation| (case, expectation)))
        .map(|(case, expectation)| {
            sandbox::validate_imported_replay(case, &bundle.manifest, &expectation, trials, root)
        }) {
        Some(Ok(_)) => (Verdict::Pass, "replay_verified"),
        Some(Err(sandbox::Finding::Failed(reason))) => (Verdict::Fail, reason),
        Some(Err(sandbox::Finding::Blocked(reason))) => (Verdict::Blocked, reason),
        None => (Verdict::Fail, "unregistered_sandbox_replay"),
    };
    check.verdict = verdict;
    check.observed =
        (verdict != Verdict::Blocked).then_some(FactValue::Bool(verdict == Verdict::Pass));
    check.reason_code = timing::id(reason);
    check.sample_ids = trials
        .iter()
        .map(|trial| trial.sample.sample_id.clone())
        .collect();
    check.evidence_refs = trials
        .iter()
        .flat_map(|trial| trial.sample.raw_refs.iter().cloned())
        .collect();
    check
}

fn candidate(manifest: &crate::alv2::types::Manifest) -> Check {
    let mut check = missing("candidate_provenance");
    check.evidence_refs = manifest
        .images
        .iter()
        .map(|image| image.witness.clone())
        .chain([
            manifest.preflight.operator_status_ref.clone(),
            manifest.preflight.migration_ref.clone(),
            manifest.wave_approval_ref.clone(),
            manifest.operator_authorization_ref.clone(),
        ])
        .collect();
    if manifest.preflight.status == PreflightStatus::Blocked {
        check.reason_code = timing::id("candidate_preflight_blocked");
        return check;
    }
    match validate_candidate(manifest) {
        Ok(()) => {
            check.verdict = Verdict::Pass;
            check.observed = Some(FactValue::Bool(true));
            check.reason_code = timing::id("candidate_verified");
        }
        Err(_) => {
            check.verdict = Verdict::Fail;
            check.observed = Some(FactValue::Bool(false));
            check.reason_code = timing::id("candidate_provenance_conflict");
        }
    }
    check
}

pub(super) fn missing(check_id: &str) -> Check {
    Check {
        check_id: timing::id(check_id),
        rule_ref: timing::id(check_id),
        operator: CheckOperator::Complete,
        expected: Some(FactValue::Bool(true)),
        observed: None,
        unit: None,
        verdict: Verdict::Blocked,
        reason_code: timing::id("missing_witness"),
        sample_ids: Vec::new(),
        evidence_refs: Vec::new(),
    }
}

pub(super) fn write(directory: &Path, report: &Report) -> Result<()> {
    let mut json =
        serde_json::to_vec_pretty(report).map_err(|_| Error::Invalid("qualification report"))?;
    json.push(b'\n');
    write_if_new(&directory.join("summary.json"), &json)?;
    write_if_new(&directory.join("summary.md"), markdown(report).as_bytes())?;
    super::checksums::write(directory).map_err(|_| Error::Invalid("qualification checksum index"))
}

fn write_if_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let root = path
        .parent()
        .ok_or(Error::Invalid("qualification output path"))?
        .canonicalize()?;
    let pending = root.join(format!(".qualification-report-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&pending)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        match std::fs::hard_link(&pending, path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or(Error::Invalid("qualification report filename"))?;
                let existing = super::checksums::bundle_file(&root, name)
                    .map_err(|_| Error::Invalid("qualification report path"))?;
                if crate::config::bounded_read(&existing, bytes.len())? != bytes {
                    return Err(Error::Invalid("existing qualification report differs"));
                }
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    })();
    let _ = std::fs::remove_file(pending);
    result
}

fn markdown(report: &Report) -> String {
    use std::fmt::Write;
    let mut text =
        format!(
        "# Qualification report\n\nRun `{}` for candidate `{}` has evidence verdict **{:?}**.\n\n",
        report.run_id.as_str(), report.candidate_commit.as_str(), report.global_verdict,
    );
    writeln!(
        text,
        "Review payload SHA-256 `{}`\n",
        report.review_payload_sha256.as_str()
    )
    .unwrap();
    writeln!(
        text,
        "| Row | Planned | Completed | Failed | Blocked | Realism | Verdict |"
    )
    .unwrap();
    writeln!(text, "| --- | ---: | ---: | ---: | ---: | ---: | --- |").unwrap();
    for row in &report.rows {
        writeln!(
            text,
            "| {} | {} | {} | {} | {} | {} | {:?} |",
            coverage::requirement(row.row_id).id,
            row.planned_cases.get(),
            row.completed_cases.get(),
            row.failed_cases.get(),
            row.blocked_cases.get(),
            row.realism_pass_count.get(),
            row.verdict,
        )
        .unwrap();
    }
    for row in &report.rows {
        if row.populations.is_empty() {
            continue;
        }
        writeln!(
            text,
            "\n## {} populations\n\n| Population | Metric | Measured | P50 ns | P95 ns | Max ns |",
            coverage::requirement(row.row_id).id
        )
        .unwrap();
        writeln!(text, "| --- | --- | ---: | ---: | ---: | ---: |").unwrap();
        for stats in &row.populations {
            let display = |v: Option<crate::alv2::types::Ns>| {
                v.map(|value| value.get().to_string())
                    .unwrap_or_else(|| "—".into())
            };
            writeln!(
                text,
                "| {} | {} | {} / {} | {} | {} | {} |",
                stats.population.as_str(),
                stats.metric.as_str(),
                stats.n.get(),
                stats.n_planned.get(),
                display(stats.p50_ns),
                display(stats.p95_ns),
                display(stats.max_ns)
            )
            .unwrap();
        }
    }
    text
}

fn review_digest(report: &Report) -> Result<crate::alv2::types::Sha> {
    let mut object =
        serde_json::to_value(report).map_err(|_| Error::Invalid("qualification report"))?;
    object
        .as_object_mut()
        .ok_or(Error::Invalid("qualification report object"))?
        .remove("review_payload_sha256");
    let mut canonical = String::new();
    super::canonical::write(&object, &mut canonical);
    Ok(evidence::digest(canonical.as_bytes()))
}
