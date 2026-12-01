use super::*;
use crate::alv2::types::Row;

#[test]
fn warm_and_cold_populations_are_distinct() {
    use CreationVariant::*;
    let populations: Vec<_> = CreationVariant::ALL
        .iter()
        .filter_map(|variant| variant.bounds().map(|bounds| (*variant, bounds)))
        .collect();
    assert_eq!(
        populations
            .iter()
            .map(|(variant, _)| variant.label())
            .collect::<Vec<_>>(),
        ["warm_standard", "warm_desktop", "cold_standard"]
    );
    assert_eq!(populations[0].0.row(), Row::Row811A);
    assert_eq!(populations[1].0.row(), Row::Row811A);
    assert_eq!(populations[2].0.row(), Row::Row811B);
    for (variant, bounds) in populations {
        assert_eq!(variant.required_trials(), 100);
        assert_eq!(bounds.cap_ns, variant.hard_observation_ns());
    }
    assert_eq!(WarmStandard.bounds().unwrap().cap_ns, 30_000_000_000);
    assert_eq!(WarmDesktop.bounds(), WarmStandard.bounds());
    assert_eq!(ColdStandard.bounds().unwrap().cap_ns, 120_000_000_000);
    for variant in CreationVariant::ALL {
        if variant.bounds().is_none() {
            assert_eq!(variant.required_trials(), 3);
            assert!(!variant.fault_kinds().is_empty() || variant.replay());
        }
    }
}

use crate::alv2::types::{
    Artifact, Attempt, AttemptOutcome, Clock, Coverage, Domain, Event, Execution, Fact, FactValue,
    Id, Int, Measure, MeasureUnit, Ns, OperationResult, Reconcile, ReconcileStatus, Sample,
    SchemaVersion, Sha, Source, Stage, Stamp, Subject, SubjectRole, UInt, Utc, Verdict, Witness,
};
use std::collections::BTreeMap;

const SCHEMA: SchemaVersion = SchemaVersion::Alv2K8sEvidenceV1;
const SECOND: u128 = 1_000_000_000;

fn id(value: &str) -> Id {
    Id::new(value).unwrap()
}

fn ns(value: u128) -> Ns {
    Ns::new(value).unwrap()
}

fn digest() -> Sha {
    Sha::new("a".repeat(64)).unwrap()
}

fn artifact(name: &str) -> Artifact {
    Artifact {
        path: format!("synthetic/{name}.json"),
        sha256: digest(),
        locator: None,
    }
}

fn stamp(at: u128) -> Stamp {
    Stamp {
        clock_id: id("test-clock"),
        utc: Utc::new("2026-01-01T00:00:00Z").unwrap(),
        mono_ns: Some(ns(at)),
        uncertainty_ns: ns(1),
    }
}

fn event(at: u128, source: Source, name: &str) -> Event {
    Event {
        at: stamp(at),
        witness: Witness {
            source,
            source_ref: id(name),
            at: stamp(at),
            artifact: artifact(name),
        },
    }
}

fn fact(value: FactValue, source: Source) -> Fact {
    Fact {
        value,
        witness: event(0, source, "fact").witness,
    }
}

fn integer(value: i64) -> FactValue {
    FactValue::Int(Int::new(value).unwrap())
}

fn state(value: &str) -> FactValue {
    FactValue::Id(id(value))
}

fn subject(name: &str, role: SubjectRole) -> Subject {
    Subject {
        subject_ref: id(name),
        resource_ref: id(name),
        role,
        owner_ref: id("owner"),
        operation_ref: Some(id(name)),
        parent_ref: None,
        original_request_sha256: Some(digest()),
    }
}

fn attempt(name: &str, ordinal: usize) -> Attempt {
    Attempt {
        attempt_id: id(name),
        ordinal: UInt::new(ordinal as u64).unwrap(),
        subject_ref: id(name),
        replica_ref: Some(id("replica")),
        request_sha256: Some(digest()),
        logical_key_sha256: Some(Sha::new(format!("{ordinal:064x}")).unwrap()),
        dispatch: stamp(0),
        finished: Some(stamp(SECOND)),
        http_status: Some(202),
        outcome: AttemptOutcome::Response,
        receipt_sha256: Some(digest()),
        resource_refs: vec![id(name)],
        witness: event(SECOND, Source::Runner, "attempt").witness,
    }
}

fn row(variant: CreationVariant) -> OperationResult {
    let sample = Sample {
        schema_version: SCHEMA,
        run_id: id("run"),
        manifest_sha256: digest(),
        case_id: id("case"),
        sample_id: id("sample"),
        variant: id(variant.label()),
        population: id(variant.label()),
        class: variant.class(),
        fixture_id: id("fixture"),
        execution: Execution::Completed,
        reason_code: id("complete"),
        subjects: vec![subject("primary", SubjectRole::Primary)],
        attempts: vec![attempt("primary", 1)],
        events: BTreeMap::new(),
        measurements: BTreeMap::new(),
        facts: BTreeMap::new(),
        metric_refs: vec![],
        fault_ids: vec![],
        reconcile_ids: vec![],
        raw_refs: vec![],
        row: variant.row(),
        utc: stamp(0).utc,
        mono_ns: ns(0),
        elapsed_ms: None,
        ok: false,
        subject_observations: vec![],
        observed_clocks: vec![Clock {
            id: id("test-clock"),
            source: Source::Runner,
            incarnation_ref: id("clock-incarnation"),
            resolution_ns: ns(1),
            alignment_error_ns: ns(0),
            calibration_ref: artifact("clock"),
        }],
    };
    OperationResult {
        sample,
        faults: vec![],
        reconciliation: vec![],
    }
}

fn measurement(start: Event, end: Event, duration: u128) -> Measure {
    Measure {
        value: ns(duration),
        unit: MeasureUnit::Ns,
        witness: end.witness.clone(),
        start,
        end,
    }
}

fn verdict(result: &OperationResult, key: &str) -> Verdict {
    validate_creation(result, &[])
        .into_iter()
        .find(|check| check.check_id.as_str() == format!("create.{key}"))
        .unwrap()
        .verdict
}

#[test]
fn ready_with_first_prompt_is_the_warm_terminal() {
    let mut result = row(CreationVariant::WarmStandard);
    let dispatch = event(0, Source::Runner, "dispatch");
    let ready = event(SECOND, Source::Runner, "ready");
    let prompt = event(2 * SECOND, Source::Runner, "prompt");
    result
        .sample
        .events
        .insert("agent_ready".into(), ready.clone());
    result
        .sample
        .events
        .insert("first_prompt_started".into(), prompt.clone());
    result.sample.measurements.insert(
        "ready_with_prompt".into(),
        measurement(dispatch.clone(), prompt.clone(), 2 * SECOND),
    );
    result.sample.measurements.insert(
        "e2e".into(),
        measurement(dispatch.clone(), prompt, 2 * SECOND),
    );
    assert_eq!(verdict(&result, "ready_with_first_prompt"), Verdict::Pass);
    result.sample.measurements.insert(
        "ready_with_prompt".into(),
        measurement(dispatch.clone(), ready, SECOND),
    );
    assert_eq!(verdict(&result, "ready_with_first_prompt"), Verdict::Fail);
    result.sample.events.remove("first_prompt_started");
    assert_eq!(
        verdict(&result, "ready_with_first_prompt"),
        Verdict::Blocked
    );
}

fn reconciliation(subject_ref: &str, domain: Domain, stage: Stage, source: Source) -> Reconcile {
    Reconcile {
        schema_version: SCHEMA,
        run_id: id("run"),
        manifest_sha256: digest(),
        case_id: id("case"),
        sample_id: id("sample"),
        reconcile_id: id(&format!("{subject_ref}-{domain:?}-{stage:?}")),
        subject_ref: id(subject_ref),
        stage,
        coverage: Coverage::Complete,
        scope_ref: id("scope"),
        witness: event(0, source, &format!("{subject_ref}-{domain:?}-{stage:?}")).witness,
        included_refs: vec![],
        excluded_refs: vec![],
        facts: BTreeMap::from([(
            "inventory_complete".into(),
            fact(FactValue::Bool(true), source),
        )]),
        row: Row::Row811B,
        utc: stamp(0).utc,
        mono_ns: ns(0),
        authority: domain,
        status: ReconcileStatus::Observed,
        expected: BTreeMap::new(),
        observed: BTreeMap::new(),
    }
}

#[test]
fn cold_failure_requires_exact_slot_and_physical_settlement() {
    let mut result = row(CreationVariant::InstallFailure);
    result.sample.facts.insert(
        "final_state".into(),
        fact(state("Failed"), Source::MongoMajority),
    );
    let failure = event(2 * SECOND, Source::MongoMajority, "failed-commit");
    result
        .sample
        .events
        .insert("failed_commit".into(), failure.clone());
    result
        .sample
        .events
        .insert("slot_release_commit".into(), failure.clone());
    result.sample.events.insert(
        "pod_absence_confirmed".into(),
        event(SECOND, Source::K8sOperator, "physical"),
    );
    assert_eq!(verdict(&result, "slot_release_same_commit"), Verdict::Pass);
    assert_eq!(verdict(&result, "physical_before_failed"), Verdict::Pass);

    for stage in [Stage::Before, Stage::Terminal, Stage::Settled] {
        let mut record = reconciliation("primary", Domain::M, stage, Source::MongoMajority);
        record.facts.insert(
            "owner_slots".into(),
            fact(integer(1), Source::MongoMajority),
        );
        record.facts.insert(
            "sandbox_state".into(),
            fact(state("Failed"), Source::MongoMajority),
        );
        if stage == Stage::Terminal {
            for (key, value) in [
                ("owner_slots", integer(1)),
                ("sandbox_state", state("Failed")),
                ("owner_limit", integer(2)),
                ("retiring_homes", integer(0)),
                ("expected_debt_ids", FactValue::Array(vec![])),
            ] {
                record.facts.insert(
                    key.into(),
                    Fact {
                        value,
                        witness: failure.witness.clone(),
                    },
                );
            }
            record.facts.insert(
                "owner_slot_released".into(),
                Fact {
                    value: FactValue::Bool(true),
                    witness: failure.witness.clone(),
                },
            );
        }
        result
            .sample
            .reconcile_ids
            .push(record.reconcile_id.clone());
        result.reconciliation.push(record);
    }
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Pass);
    result.reconciliation[1]
        .facts
        .get_mut("owner_slots")
        .unwrap()
        .value = integer(2);
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Fail);
    result.reconciliation[1]
        .facts
        .get_mut("owner_slots")
        .unwrap()
        .value = integer(1);
    result.reconciliation[1]
        .facts
        .get_mut("owner_slot_released")
        .unwrap()
        .value = FactValue::Bool(false);
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Fail);
    result.sample.events.insert(
        "slot_release_commit".into(),
        event(3 * SECOND, Source::MongoMajority, "separate-commit"),
    );
    assert_eq!(verdict(&result, "slot_release_same_commit"), Verdict::Fail);
    result.sample.events.insert(
        "pod_absence_confirmed".into(),
        event(3 * SECOND, Source::K8sOperator, "too-late"),
    );
    assert_eq!(verdict(&result, "physical_before_failed"), Verdict::Fail);
}

#[test]
fn ten_failures_then_success_keeps_all_original_attempts() {
    let mut result = row(CreationVariant::TenFailuresThenSuccess);
    result.sample.subjects.clear();
    result.sample.attempts.clear();
    for ordinal in 1..=11 {
        let name = format!("attempt-{ordinal}");
        result.sample.subjects.push(subject(
            &name,
            if ordinal == 11 {
                SubjectRole::Replacement
            } else {
                SubjectRole::AffectedOperation
            },
        ));
        result.sample.attempts.push(attempt(&name, ordinal));
        let mut terminal = reconciliation(&name, Domain::M, Stage::Terminal, Source::MongoMajority);
        terminal.facts.insert(
            "sandbox_state".into(),
            fact(
                state(if ordinal == 11 { "Active" } else { "Failed" }),
                Source::MongoMajority,
            ),
        );
        terminal.facts.insert(
            "owner_slot_released".into(),
            fact(FactValue::Bool(ordinal < 11), Source::MongoMajority),
        );
        result.reconciliation.push(terminal);
    }
    assert_eq!(verdict(&result, "original_attempts"), Verdict::Pass);
    let last = result.sample.attempts.pop().unwrap();
    assert_eq!(verdict(&result, "original_attempts"), Verdict::Fail);
    result.sample.attempts.push(last);
    result.sample.attempts[4].http_status = Some(409);
    assert_eq!(verdict(&result, "original_attempts"), Verdict::Fail);
}

#[test]
fn orphan_or_missing_authority_prevents_pass() {
    let mut result = row(CreationVariant::WarmStandard);
    result.sample.facts.insert(
        "orphan_pod_count".into(),
        fact(integer(1), Source::K8sOperator),
    );
    assert_eq!(verdict(&result, "orphan_pod_count"), Verdict::Fail);
    assert_eq!(
        verdict(&result, "independent_authorities"),
        Verdict::Blocked
    );
    for (domain, source) in [
        (Domain::M, Source::MongoMajority),
        (Domain::R, Source::Runtime),
        (Domain::K, Source::K8sOperator),
        (Domain::N, Source::NyxidAudit),
        (Domain::G, Source::CmaegAudit),
    ] {
        for stage in [Stage::Before, Stage::Settled] {
            let mut record = reconciliation("primary", domain, stage, source);
            record.row = result.sample.row;
            result
                .sample
                .reconcile_ids
                .push(record.reconcile_id.clone());
            result.reconciliation.push(record);
        }
    }
    assert_eq!(verdict(&result, "independent_authorities"), Verdict::Pass);
    result.reconciliation.pop();
    assert_eq!(
        verdict(&result, "independent_authorities"),
        Verdict::Blocked
    );
}
