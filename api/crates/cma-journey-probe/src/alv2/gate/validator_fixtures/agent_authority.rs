use super::{fixture, materialize_clocks, planned_matrix};
use crate::alv2::{
    evidence::digest,
    gate::{case_report, coverage, report},
    types::{CaseClass, Execution, Manifest, Row, Source, Verdict},
    workspace_agent::{agent_authority_fixture, AuthorityMutation},
};
use std::path::Path;

pub(super) fn report_unavailable_fault_trials() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut bundle = planned_matrix(&coverage::registered_cases(), Some(Row::Row815));
    materialize_authority_clocks(root, &mut bundle.manifest);
    bundle.manifest_sha256 = digest(&serde_json::to_vec(&bundle.manifest).unwrap());
    let cases: Vec<_> = bundle
        .manifest
        .cases
        .iter()
        .filter(|case| {
            case.class == CaseClass::Fault && case.variant.as_str() == "stop_background_activity"
        })
        .collect();
    assert_eq!(cases.len(), 3);
    for case in &cases {
        let result = agent_authority_fixture(
            root,
            &bundle.manifest,
            &bundle.manifest_sha256,
            case,
            case.case_id.clone(),
            AuthorityMutation::None,
        );
        bundle.samples.push(result.sample);
        bundle.faults.extend(result.faults);
        bundle.reconciliation.extend(result.reconciliation);
    }
    let case_checks: Vec<_> = cases
        .iter()
        .map(|case| format!("case.{}", case.case_id))
        .collect();
    let baseline = report::compute(root, &bundle).unwrap();
    let row = &baseline.rows[0];
    assert_eq!(row.completed_cases.get(), 3);
    for key in &case_checks {
        assert_eq!(case_verdict(row, key), Verdict::Pass);
    }

    let unavailable = bundle.samples.pop().unwrap();
    bundle
        .faults
        .retain(|fault| fault.sample_id != unavailable.sample_id);
    bundle
        .reconciliation
        .retain(|record| record.sample_id != unavailable.sample_id);
    let not_started = crate::alv2::evidence::sample_for_case(
        &bundle.manifest,
        &bundle.manifest_sha256,
        cases[2],
        unavailable.sample_id.clone(),
        &fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1),
        Execution::NotStarted,
        fixture::id("fixture-not-started"),
    )
    .unwrap();
    for present in [None, Some(not_started)] {
        bundle.samples.extend(present);
        let report = report::compute(root, &bundle).unwrap();
        let row = &report.rows[0];
        assert_eq!(report.global_verdict, Verdict::Blocked);
        assert_eq!(row.completed_cases.get(), 2);
        assert_eq!(row.failed_cases.get(), 0);
        for key in &case_checks[..2] {
            assert_eq!(case_verdict(row, key), Verdict::Pass);
        }
        assert_eq!(case_verdict(row, &case_checks[2]), Verdict::Blocked);
    }
}

fn case_verdict(row: &crate::alv2::types::RowReport, check_id: &str) -> Verdict {
    row.checks
        .iter()
        .find(|check| check.check_id.as_str() == check_id)
        .unwrap()
        .verdict
}

#[test]
fn f47_stop_quiesces_the_process_and_preserves_home_and_conversation() {
    assert_agent_authority("stop_background_activity", AuthorityMutation::None, None);
}

#[test]
fn f48_stop_rejects_a_remaining_process_or_a_growing_marker() {
    assert_agent_authority(
        "stop_background_activity",
        AuthorityMutation::LivePid,
        Some("runtime_process_zero_after_stop"),
    );
    assert_agent_authority(
        "stop_background_activity",
        AuthorityMutation::MarkerGrowth,
        Some("writer_stays_quiescent"),
    );
}

#[test]
fn f53_delete_unbinds_the_signed_target_and_preserves_the_shared_connection() {
    assert_agent_authority("delete_bound_agent", AuthorityMutation::None, None);
}

#[test]
fn f54_delete_rejects_a_retained_target_or_an_unrelated_unbind() {
    for mutation in [
        AuthorityMutation::RetainedOldRoute,
        AuthorityMutation::RemovedUnrelatedRoute,
    ] {
        assert_agent_authority(
            "delete_bound_agent",
            mutation,
            Some("gateway_followup_scope"),
        );
    }
}

fn assert_agent_authority(variant: &str, mutation: AuthorityMutation, reason: Option<&str>) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut bundle = planned_matrix(&coverage::registered_cases(), Some(Row::Row815));
    let manifest = &mut bundle.manifest;
    materialize_authority_clocks(root, manifest);
    let manifest_sha256 = digest(&serde_json::to_vec(manifest).unwrap());
    let case = manifest
        .cases
        .iter()
        .find(|case| case.class == CaseClass::Fault && case.variant.as_str() == variant)
        .unwrap();
    let result = agent_authority_fixture(
        root,
        manifest,
        &manifest_sha256,
        case,
        fixture::id(variant),
        mutation,
    );
    let mut checks = Vec::new();
    let expected = reason.map_or(Verdict::Pass, |_| Verdict::Fail);
    assert_eq!(
        case_report::assess(root, manifest, case, &result, &mut checks),
        expected,
        "{variant} {mutation:?}: {checks:?}"
    );
    let nonpassing: Vec<_> = checks
        .iter()
        .filter(|check| check.verdict != Verdict::Pass)
        .map(|check| (check.verdict, check.reason_code.as_str()))
        .collect();
    assert_eq!(
        nonpassing,
        reason
            .into_iter()
            .map(|reason| (Verdict::Fail, reason))
            .collect::<Vec<_>>(),
        "{variant} {mutation:?}"
    );
}

fn materialize_authority_clocks(root: &Path, manifest: &mut Manifest) {
    materialize_clocks(
        root,
        manifest,
        &[
            ("runner", Source::Runner),
            ("operator", Source::Operator),
            ("mongo", Source::MongoMajority),
            ("runtime", Source::Runtime),
            ("k8s", Source::K8sOperator),
            ("nyxid", Source::NyxidAudit),
            ("gateway", Source::CmaegAudit),
        ],
    );
}
