use super::{empty_bundle, fixture};
use crate::alv2::{
    evidence::{validate_manifest, EvidenceBundle},
    gate::{catalog, coverage, report, Scope},
    types::{CaseClass, CaseSpec, PlanCase, Purpose, Row, Verdict},
};

pub(in crate::alv2::gate) fn planned_matrix(
    registered: &[CaseSpec],
    scope: Option<Row>,
) -> EvidenceBundle {
    let purpose = if scope.is_some() {
        Purpose::RowDiagnostic
    } else {
        Purpose::FullGate
    };
    let mut bundle = empty_bundle(purpose);
    bundle.manifest.cases.clear();
    for spec in registered
        .iter()
        .filter(|spec| scope.is_none_or(|row| row == spec.row))
    {
        let row = coverage::requirement(spec.row);
        let count = match spec.class {
            CaseClass::Realism | CaseClass::Warmup => 1,
            CaseClass::Sla => catalog::MIN_SLA_CASES,
            CaseClass::Workload | CaseClass::Fault | CaseClass::Conformance => row
                .variants
                .iter()
                .find(|variant| variant.name == spec.variant)
                .map_or(catalog::MIN_TRIALS, |variant| variant.minimum_cases),
        };
        bundle
            .manifest
            .cases
            .extend((1..=count).map(|ordinal| PlanCase {
                case_id: fixture::id(&format!(
                    "case-{}-{}-{:?}-{ordinal}",
                    row.id, spec.variant, spec.class
                )),
                row_id: spec.row,
                variant: fixture::id(spec.variant),
                population: fixture::id(spec.population),
                class: spec.class,
                fixture_id: fixture::id("fixture"),
                ordinal: fixture::uint(ordinal as u64),
                max_observation_ns: fixture::ns(400_000_000_000),
                expected_fault_kinds: spec.expected_fault_kinds.to_vec(),
                scenario_offset_tolerance_ns: fixture::ns(1),
                max_observation_gap_ns: fixture::ns(1),
            }));
    }
    validate_manifest(&bundle.manifest).unwrap();
    bundle
}

#[test]
fn f26_full_required_rows_survive_an_incomplete_manifest() {
    let root = tempfile::tempdir().unwrap();
    let registered = coverage::registered_cases();
    let mut bundle = planned_matrix(&registered, None);
    assert_eq!(
        coverage::validate(&bundle.manifest, &Scope::All, &registered),
        Ok(())
    );
    let omitted = Row::Row835;
    bundle.manifest.cases.retain(|case| case.row_id != omitted);
    let report = report::compute(root.path(), &bundle).unwrap();
    assert_eq!(report.coverage.rows_required.get(), 19);
    assert_eq!(report.coverage.rows_reported.get(), 19);
    assert_eq!(report.coverage.rows_blocked.get(), 19);
    assert_eq!(report.global_verdict, Verdict::Blocked);
    let row = report
        .rows
        .iter()
        .find(|row| row.row_id == omitted)
        .unwrap();
    assert_eq!(row.planned_cases.get(), 0);
    assert!(row
        .checks
        .iter()
        .any(|check| check.check_id.as_str() == "population.sse_resume"));
}

#[test]
fn f28_realism_is_required_with_healthy_and_fault_plans_intact() {
    let root = tempfile::tempdir().unwrap();
    let registered = coverage::registered_cases();
    let mut bundle = planned_matrix(&registered, Some(Row::Row815));
    let scope = Scope::Row(coverage::requirement(Row::Row815));
    assert_eq!(
        coverage::validate(&bundle.manifest, &scope, &registered),
        Ok(())
    );
    let before = bundle.manifest.cases.len();
    bundle
        .manifest
        .cases
        .retain(|case| case.class != CaseClass::Realism);
    assert_eq!(bundle.manifest.cases.len(), before - 1);
    assert_eq!(
        coverage::validate(&bundle.manifest, &scope, &registered),
        Err(coverage::Issue::MissingRealism)
    );
    let report = report::compute(root.path(), &bundle).unwrap();
    assert_eq!(report.rows[0].realism_pass_count.get(), 0);
    assert_eq!(report.rows[0].verdict, Verdict::Blocked);
    assert!(report.rows[0].checks.iter().any(|check| {
        check.check_id.as_str() == "realism" && check.verdict == Verdict::Blocked
    }));
}

#[test]
fn f34_full_gate_preserves_blocked_checks_when_another_row_fails() {
    use crate::alv2::{evidence::sample_for_case, types::Execution};

    let root = tempfile::tempdir().unwrap();
    let mut bundle = planned_matrix(&coverage::registered_cases(), None);
    let failed = bundle
        .manifest
        .cases
        .iter()
        .find(|case| case.row_id == Row::Row814 && case.variant.as_str() == "turn_admit")
        .unwrap();
    let missing = bundle
        .manifest
        .cases
        .iter()
        .find(|case| case.row_id == Row::Row815 && case.class == CaseClass::Sla)
        .unwrap();
    let failed_check = format!("case.{}", failed.case_id);
    let missing_check = format!("case.{}", missing.case_id);
    bundle.samples.push(
        sample_for_case(
            &bundle.manifest,
            &bundle.manifest_sha256,
            failed,
            fixture::id("failed-turn"),
            &fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1),
            Execution::Failed,
            fixture::id("failed-observation"),
        )
        .unwrap(),
    );
    let report = report::compute(root.path(), &bundle).unwrap();
    assert_eq!(report.global_verdict, Verdict::Fail);
    for (row, key, verdict) in [
        (Row::Row814, failed_check, Verdict::Fail),
        (Row::Row815, missing_check, Verdict::Blocked),
    ] {
        let observed = report
            .rows
            .iter()
            .find(|entry| entry.row_id == row)
            .unwrap();
        assert_eq!(observed.verdict, verdict);
        assert!(observed
            .checks
            .iter()
            .any(|check| { check.check_id.as_str() == key && check.verdict == verdict }));
    }
}
