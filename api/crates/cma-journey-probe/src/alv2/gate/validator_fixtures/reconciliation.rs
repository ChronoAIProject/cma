use super::{empty_bundle, fixture};
use crate::alv2::{
    evidence::{digest, sample_for_case},
    gate::{case_report, report},
    reconcile::{local_atomic_release, steady, DOMAINS},
    types::{
        Coverage, Domain, Execution, Fact, FactItem, FactValue, Int, OperationResult, Purpose,
        Reconcile, ReconcileStatus, Row, Sample, Source, Stage, Subject, SubjectRole, Verdict,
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
    for authority in DOMAINS {
        for stage in [Stage::Before, Stage::Settled] {
            result
                .reconciliation
                .push(record(&result.sample, authority, stage));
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

pub(super) fn record(sample: &Sample, authority: Domain, stage: Stage) -> Reconcile {
    let source = match authority {
        Domain::M => Source::MongoMajority,
        Domain::R => Source::Runtime,
        Domain::K => Source::K8sOperator,
        Domain::N => Source::NyxidAudit,
        Domain::G => Source::CmaegAudit,
    };
    let name = format!("record-{authority:?}-{stage:?}");
    let witness = fixture::witness(&name, source);
    let subject = &sample.subjects[0].subject_ref;
    Reconcile {
        schema_version: sample.schema_version,
        run_id: sample.run_id.clone(),
        manifest_sha256: sample.manifest_sha256.clone(),
        case_id: sample.case_id.clone(),
        sample_id: sample.sample_id.clone(),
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
                witness: witness.clone(),
            },
        )]),
        row: sample.row,
        utc: witness.at.utc,
        mono_ns: witness.at.mono_ns.unwrap(),
        authority,
        status: ReconcileStatus::Observed,
        expected: BTreeMap::new(),
        observed: BTreeMap::new(),
    }
}

fn bind_fact(record: &mut Reconcile, key: &str, value: FactValue) {
    record.facts.insert(
        key.into(),
        Fact {
            value,
            witness: record.witness.clone(),
        },
    );
}

fn count(value: i64) -> FactValue {
    FactValue::Int(Int::new(value).unwrap())
}

fn install_failure() -> (Sample, Reconcile, Reconcile, Vec<(&'static str, FactValue)>) {
    let bundle = empty_bundle(Purpose::RowDiagnostic);
    let mut case = bundle.manifest.cases[0].clone();
    case.row_id = Row::Row811B;
    case.variant = fixture::id("install_failure");
    case.population = case.variant.clone();
    case.class = crate::alv2::types::CaseClass::Fault;
    let mut sample = sample_for_case(
        &bundle.manifest,
        &bundle.manifest_sha256,
        &case,
        fixture::id("cold-sample"),
        &fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1),
        Execution::Completed,
        fixture::id("install-failure"),
    )
    .unwrap();
    sample.subjects.push(Subject {
        subject_ref: fixture::id("sandbox"),
        role: SubjectRole::Primary,
        owner_ref: fixture::id("owner"),
        resource_ref: fixture::id("original-sandbox"),
        operation_ref: Some(fixture::id("create-operation")),
        parent_ref: None,
        original_request_sha256: Some(digest(b"original create")),
    });
    let mut before = record(&sample, Domain::M, Stage::Before);
    bind_fact(&mut before, "owner_slots", count(1));
    let mut terminal = record(&sample, Domain::M, Stage::Terminal);
    for (key, value) in [
        ("owner_slots", count(1)),
        ("owner_limit", count(2)),
        ("retiring_homes", count(0)),
        ("owner_slot_released", FactValue::Bool(true)),
        (
            "transaction_duration_ns",
            FactValue::Id(fixture::id("9999999")),
        ),
        ("transaction_external_io_count", count(0)),
    ] {
        bind_fact(&mut terminal, key, value);
    }
    let failed = FactValue::Id(fixture::id("failed"));
    let expected = vec![
        ("sandbox_state", failed.clone()),
        ("workspace_state", failed.clone()),
        ("worktree_state", failed.clone()),
        ("agent_state", failed),
        (
            "expected_debt_ids",
            FactValue::Array(vec![FactItem::Id(fixture::id("retire-key"))]),
        ),
    ];
    for (key, value) in &expected {
        bind_fact(&mut terminal, key, value.clone());
    }
    (sample, before, terminal, expected)
}

#[test]
fn f45_install_failure_releases_the_local_owner_slot_in_the_terminal_commit() {
    let (sample, before, terminal, expected) = install_failure();
    assert_eq!(
        local_atomic_release(&before, &terminal, &terminal.witness.artifact, &expected, 1),
        Verdict::Pass
    );
    let mut settled: Vec<_> = DOMAINS
        .into_iter()
        .map(|domain| record(&sample, domain, Stage::Settled))
        .collect();
    for key in [
        "active_lease_ids",
        "unfinished_command_ids",
        "unsettled_debt_ids",
        "dead_letter_ids",
    ] {
        bind_fact(&mut settled[0], key, FactValue::Array(vec![]));
    }
    bind_fact(&mut settled[1], "staging_ids", FactValue::Array(vec![]));
    assert_eq!(steady(&settled, &[], &[]), Verdict::Pass);
}

#[test]
fn f46_install_failure_rejects_wrong_quota_or_a_later_release() {
    let (sample, before, terminal, expected) = install_failure();
    let mut wrong_count = terminal.clone();
    bind_fact(&mut wrong_count, "owner_slots", count(2));
    let mut unreleased = terminal.clone();
    bind_fact(
        &mut unreleased,
        "owner_slot_released",
        FactValue::Bool(false),
    );
    let mut late = terminal.clone();
    late.facts.get_mut("owner_slot_released").unwrap().witness =
        record(&sample, Domain::M, Stage::Settled).witness;

    for observed in [wrong_count, unreleased, late] {
        assert_eq!(
            local_atomic_release(&before, &observed, &terminal.witness.artifact, &expected, 1),
            Verdict::Fail
        );
    }
}
