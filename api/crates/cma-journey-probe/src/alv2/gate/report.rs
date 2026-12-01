use super::{coverage, timing};
use crate::alv2::{
    create,
    evidence::{self, Error, EvidenceBundle, Result},
    idempotency,
    reconcile::{combine, scope_complete},
    types::{
        Check, CheckOperator, Execution, FactValue, Id, PlanCase, Purpose, Report, ReportCoverage,
        Row, RowReport, Sample, Verdict,
    },
    workspace_agent,
};
use std::{collections::BTreeMap, io::Write, path::Path};

pub(super) fn compute(bundle: &EvidenceBundle) -> Result<Report> {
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
        .map(|(&row, plans)| assess_row(bundle, &samples, row, plans))
        .collect();
    let mut global_checks = vec![
        missing("physical_gates"),
        missing("cleanup_witness"),
        missing("approval_verification"),
    ];
    if bundle.manifest.purpose == Purpose::RowDiagnostic {
        global_checks.push(missing("full_gate_coverage"));
    }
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

fn assess_row(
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
        let case_verdict = match result.as_ref() {
            None => Verdict::Blocked,
            Some(result)
                if matches!(
                    result.sample.execution,
                    Execution::Failed | Execution::Timeout
                ) =>
            {
                Verdict::Fail
            }
            Some(result) if result.sample.execution != Execution::Completed => Verdict::Blocked,
            Some(result) => {
                let scope = scope_complete(&result.sample, &result.reconciliation, &[]).verdict;
                if matches!(row, Row::Row811A | Row::Row811B) {
                    let row_checks = create::validate_creation(result, &bundle.manifest.clocks);
                    let verdict = combine(
                        std::iter::once(scope).chain(row_checks.iter().map(|check| check.verdict)),
                    );
                    checks.extend(row_checks);
                    verdict
                } else if matches!(row, Row::Row812 | Row::Row813 | Row::Row814 | Row::Row815) {
                    let findings = workspace_agent::assess(case, result, &bundle.manifest.clocks);
                    let mut verdicts = vec![scope];
                    for (index, finding) in findings.into_iter().enumerate() {
                        let (verdict, reason) = match finding {
                            workspace_agent::Rejection::Missing(reason) => {
                                (Verdict::Blocked, reason)
                            }
                            workspace_agent::Rejection::Contradicted(reason) => {
                                (Verdict::Fail, reason)
                            }
                        };
                        let mut check = missing(&format!("{}.{}", case.case_id.as_str(), index));
                        check.verdict = verdict;
                        check.reason_code = timing::id(reason);
                        check.sample_ids = vec![result.sample.sample_id.clone()];
                        check.evidence_refs = result.sample.raw_refs.clone();
                        checks.push(check);
                        verdicts.push(verdict);
                    }
                    combine(verdicts)
                } else if matches!(
                    row,
                    Row::Row831 | Row::Row832 | Row::Row833 | Row::Row834 | Row::Row835
                ) {
                    let registered = idempotency::cases();
                    let spec = registered.iter().find(|spec| {
                        spec.row == row
                            && spec.variant == case.variant.as_str()
                            && spec.class == case.class
                    });
                    let result = spec.map_or(Verdict::Fail, |spec| {
                        match idempotency::validate_imported(&bundle.manifest, spec, result, None) {
                            Ok(()) => Verdict::Pass,
                            Err(idempotency::Issue::Contradiction(_)) => Verdict::Fail,
                            Err(idempotency::Issue::Missing(_)) => Verdict::Blocked,
                        }
                    });
                    combine([scope, result])
                } else {
                    combine([scope, Verdict::Blocked])
                }
            }
        };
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
    for operation in required.replay_operations {
        let name = format!("operation_replay_{operation}");
        let trials = plan
            .iter()
            .filter(|case| {
                case.variant.as_str() == name
                    && case.class == crate::alv2::types::CaseClass::Conformance
            })
            .count();
        if trials < super::catalog::MIN_TRIALS {
            checks.push(missing(&name));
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

fn missing(check_id: &str) -> Check {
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
    let json =
        serde_json::to_vec_pretty(report).map_err(|_| Error::Invalid("qualification report"))?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join("summary.json"))?;
    output.write_all(&json)?;
    output.write_all(b"\n")?;
    output.sync_all()?;
    Ok(())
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
