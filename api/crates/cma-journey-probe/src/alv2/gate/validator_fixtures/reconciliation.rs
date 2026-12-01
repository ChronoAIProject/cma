use super::{empty_bundle, fixture};
use crate::alv2::{
    evidence::{digest, sample_for_case},
    gate::{case_report, report},
    types::{
        Coverage, Domain, Execution, Fact, FactValue, OperationResult, Purpose, Reconcile,
        ReconcileStatus, Source, Stage, Subject, SubjectRole, Verdict,
    },
};
use std::collections::BTreeMap;

#[test]
fn f33_missing_authority_and_missing_cleanup_remain_explicit() {
    let mut bundle = empty_bundle(Purpose::FullGate);
    let case = &bundle.manifest.cases[0];
    let stamp = fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1);
    let mut sample = sample_for_case(
        &bundle.manifest,
        &bundle.manifest_sha256,
        case,
        fixture::id("sample"),
        &stamp,
        Execution::Completed,
        fixture::id("fixture-observed"),
    )
    .unwrap();
    let subject = fixture::id("primary");
    sample.subjects.push(Subject {
        subject_ref: subject.clone(),
        role: SubjectRole::Primary,
        owner_ref: fixture::id("owner"),
        resource_ref: fixture::id("sandbox"),
        operation_ref: Some(fixture::id("start")),
        parent_ref: None,
        original_request_sha256: Some(digest(b"request")),
    });
    let mut result = OperationResult {
        sample,
        faults: vec![],
        reconciliation: vec![],
    };
    for (authority, source) in [
        (Domain::M, Source::MongoMajority),
        (Domain::R, Source::Runtime),
        (Domain::K, Source::K8sOperator),
        (Domain::N, Source::NyxidAudit),
        (Domain::G, Source::CmaegAudit),
    ] {
        for stage in [Stage::Before, Stage::Settled] {
            let name = format!("record-{authority:?}-{stage:?}");
            let witness = fixture::witness(&name, source);
            result.reconciliation.push(Reconcile {
                schema_version: result.sample.schema_version,
                run_id: result.sample.run_id.clone(),
                manifest_sha256: result.sample.manifest_sha256.clone(),
                case_id: result.sample.case_id.clone(),
                sample_id: result.sample.sample_id.clone(),
                reconcile_id: fixture::id(&name),
                subject_ref: subject.clone(),
                stage,
                coverage: Coverage::Complete,
                scope_ref: fixture::id("scope"),
                witness: witness.clone(),
                included_refs: vec![subject.clone()],
                excluded_refs: vec![],
                facts: BTreeMap::from([(
                    "inventory_complete".into(),
                    Fact {
                        value: FactValue::Bool(true),
                        witness,
                    },
                )]),
                row: result.sample.row,
                utc: stamp.utc.clone(),
                mono_ns: fixture::ns(100),
                authority,
                status: ReconcileStatus::Observed,
                expected: BTreeMap::new(),
                observed: BTreeMap::new(),
            });
        }
    }
    let mut checks = Vec::new();
    assert_eq!(
        case_report::reconciliation_checks(case, &result, &mut checks),
        Verdict::Pass
    );
    assert_eq!(checks.len(), 10);
    result
        .reconciliation
        .retain(|record| (record.authority, record.stage) != (Domain::N, Stage::Settled));
    checks.clear();
    assert_eq!(
        case_report::reconciliation_checks(case, &result, &mut checks),
        Verdict::Blocked
    );
    let missing: Vec<_> = checks
        .iter()
        .filter(|check| check.verdict != Verdict::Pass)
        .collect();
    assert_eq!(missing.len(), 1);
    assert_eq!(
        missing[0].check_id.as_str(),
        "reconcile.4.case.primary.N.settled"
    );
    assert_eq!(
        missing[0].reason_code.as_str(),
        "missing_reconciliation_observation"
    );
    assert!(missing[0].evidence_refs.is_empty());

    bundle.samples.push(result.sample);
    bundle.reconciliation = result.reconciliation;
    let root = tempfile::tempdir().unwrap();
    let report = report::compute(root.path(), &bundle).unwrap();
    assert_eq!(report.cleanup_ref, None);
    let cleanup = report
        .global_checks
        .iter()
        .find(|check| check.check_id.as_str() == "cleanup_witness")
        .unwrap();
    assert_eq!(cleanup.verdict, Verdict::Blocked);
}
