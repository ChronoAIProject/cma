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
    Artifact, Attempt, AttemptOutcome, Clock, Coverage, Domain, Event, Execution, Fact, FactItem,
    FactValue, Id, Int, Measure, MeasureUnit, Ns, OperationResult, Reconcile, ReconcileStatus,
    Sample, SchemaVersion, Sha, Source, Stage, Stamp, Subject, SubjectObservation, SubjectRole,
    UInt, Utc, Verdict, Witness,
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

    let observed = admission_observation(&result.sample.attempts[0], 0);
    let mut observed = failed_observation(observed, 0);
    observed
        .events
        .insert("failed_commit".into(), failure.clone());
    result.sample.subject_observations.push(observed.clone());
    add_failed_records(&mut result, &observed);
    let terminal_index = result
        .reconciliation
        .iter()
        .position(|r| r.authority == Domain::M && r.stage == Stage::Terminal)
        .unwrap();
    // Align the exact transaction receipt with the case's Failed event.
    for fact in result.reconciliation[terminal_index].facts.values_mut() {
        fact.witness = failure.witness.clone();
    }
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Pass);

    result.reconciliation[terminal_index]
        .facts
        .get_mut("transaction_duration_ns")
        .unwrap()
        .value = state("10000000");
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Fail);
    result.reconciliation[terminal_index]
        .facts
        .get_mut("transaction_duration_ns")
        .unwrap()
        .value = state("1000000");
    result.reconciliation[terminal_index]
        .facts
        .get_mut("transaction_external_io_count")
        .unwrap()
        .value = integer(1);
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Fail);
    result.reconciliation[terminal_index]
        .facts
        .get_mut("transaction_external_io_count")
        .unwrap()
        .value = integer(0);

    let observed = &mut result.sample.subject_observations[0];
    for key in ["startup_children_admitted", "startup_command_admitted"] {
        observed.facts.get_mut(key).unwrap().value = FactValue::Bool(true);
    }
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Blocked);
    insert_facts(
        &mut result.reconciliation[terminal_index].facts,
        &failure,
        &[
            ("workspace_state", state("Failed")),
            ("worktree_state", state("Failed")),
            ("agent_state", state("Failed")),
            ("command_state", state("Failed")),
        ],
    );
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Pass);
    result.reconciliation[terminal_index]
        .facts
        .get_mut("command_state")
        .unwrap()
        .value = state("Queued");
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Fail);
    result.reconciliation[terminal_index]
        .facts
        .get_mut("command_state")
        .unwrap()
        .value = state("Failed");

    result.reconciliation[terminal_index]
        .facts
        .get_mut("owner_slots")
        .unwrap()
        .value = integer(2);
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Fail);
    result.reconciliation[terminal_index]
        .facts
        .get_mut("owner_slots")
        .unwrap()
        .value = integer(1);
    result.reconciliation[terminal_index]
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
        let time = (ordinal as u128 - 1) * 10 * SECOND;
        let mut initial = attempt(&name, ordinal);
        initial.dispatch = stamp(time);
        initial.finished = Some(stamp(time + SECOND));
        result.sample.attempts.push(initial.clone());
        let observed = admission_observation(&initial, time);
        if ordinal < 11 {
            let observed = failed_observation(observed, time);
            add_failed_records(&mut result, &observed);
            result.sample.subject_observations.push(observed);
        } else {
            for stage in [Stage::Terminal, Stage::Settled] {
                let mut terminal = reconciliation(&name, Domain::M, stage, Source::MongoMajority);
                terminal.witness =
                    event(time + 4 * SECOND, Source::MongoMajority, "success").witness;
                let witness = Event {
                    at: terminal.witness.at.clone(),
                    witness: terminal.witness.clone(),
                };
                insert_facts(
                    &mut terminal.facts,
                    &witness,
                    &[
                        ("sandbox_state", state("Active")),
                        ("terminal_operation_ref", state(&name)),
                        ("terminal_resource_ref", state(&name)),
                    ],
                );
                attach(&mut result, terminal);
            }
            result.sample.subject_observations.push(observed);
        }
    }
    assert_eq!(verdict(&result, "original_attempts"), Verdict::Pass);
    let prior = result.sample.attempts[10].dispatch.clone();
    result.sample.attempts[10].dispatch = stamp(1);
    assert_eq!(verdict(&result, "original_attempts"), Verdict::Fail);
    result.sample.attempts[10].dispatch = prior;
    let unsettled = result
        .reconciliation
        .iter_mut()
        .find(|r| {
            r.subject_ref == id("attempt-4")
                && r.authority == Domain::M
                && r.stage == Stage::Settled
        })
        .unwrap();
    unsettled.facts.get_mut("unsettled_debt_ids").unwrap().value = ids(&["debt"]);
    assert_eq!(verdict(&result, "original_attempts"), Verdict::Fail);
    let unsettled = result
        .reconciliation
        .iter_mut()
        .find(|r| {
            r.subject_ref == id("attempt-4")
                && r.authority == Domain::M
                && r.stage == Stage::Settled
        })
        .unwrap();
    unsettled.facts.get_mut("unsettled_debt_ids").unwrap().value = ids(&[]);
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

fn ids(values: &[&str]) -> FactValue {
    FactValue::Array(values.iter().map(|value| FactItem::Id(id(value))).collect())
}

fn insert_facts(facts: &mut BTreeMap<String, Fact>, event: &Event, values: &[(&str, FactValue)]) {
    for (key, value) in values {
        facts.insert(
            (*key).into(),
            Fact {
                value: value.clone(),
                witness: event.witness.clone(),
            },
        );
    }
}

fn admission_observation(attempt: &Attempt, time: u128) -> SubjectObservation {
    let admitted = event(time + SECOND, Source::MongoMajority, "admitted");
    let mut facts = BTreeMap::new();
    insert_facts(
        &mut facts,
        &admitted,
        &[
            (
                "admitted_operation_ref",
                FactValue::Id(attempt.subject_ref.clone()),
            ),
            (
                "admitted_resource_ref",
                FactValue::Id(attempt.subject_ref.clone()),
            ),
            (
                "admitted_request_sha256",
                state(attempt.request_sha256.as_ref().unwrap().as_str()),
            ),
            (
                "admission_receipt_sha256",
                state(attempt.receipt_sha256.as_ref().unwrap().as_str()),
            ),
            (
                "admitted_logical_key_sha256",
                state(attempt.logical_key_sha256.as_ref().unwrap().as_str()),
            ),
            ("originating_fence", integer(1)),
            ("startup_children_admitted", FactValue::Bool(false)),
            ("startup_command_admitted", FactValue::Bool(false)),
            ("managed_credential", FactValue::Bool(true)),
            ("original_issuance_ref", state("original-issuance")),
        ],
    );
    SubjectObservation {
        subject_ref: attempt.subject_ref.clone(),
        events: BTreeMap::from([("durable_admitted".into(), admitted)]),
        measurements: BTreeMap::new(),
        facts,
    }
}

fn failed_observation(mut observed: SubjectObservation, time: u128) -> SubjectObservation {
    let fencing = event(time + 2 * SECOND, Source::MongoMajority, "fencing");
    let physical = event(time + 3 * SECOND, Source::K8sOperator, "physical");
    let failed = event(time + 4 * SECOND, Source::MongoMajority, "failed");
    let external = event(time + 6 * SECOND, Source::Runner, "external");
    insert_facts(
        &mut observed.facts,
        &fencing,
        &[
            (
                "rollback_operation_ref",
                FactValue::Id(observed.subject_ref.clone()),
            ),
            ("home_release_required", FactValue::Bool(false)),
            ("rollback_generation", integer(1)),
        ],
    );
    insert_facts(
        &mut observed.facts,
        &physical,
        &[("physical_generation", integer(1))],
    );
    observed.events.extend([
        ("rollback_entered".into(), fencing),
        ("pod_absence_confirmed".into(), physical),
        ("failed_commit".into(), failed.clone()),
        ("slot_release_commit".into(), failed.clone()),
        ("external_settled".into(), external.clone()),
    ]);
    observed.measurements.insert(
        "failed_to_settlement".into(),
        measurement(failed, external, 2 * SECOND),
    );
    observed
}

fn attach(result: &mut OperationResult, mut record: Reconcile) {
    record.row = result.sample.row;
    result
        .sample
        .reconcile_ids
        .push(record.reconcile_id.clone());
    result.reconciliation.push(record);
}

fn add_failed_records(result: &mut OperationResult, observed: &SubjectObservation) {
    use super::identity::set_value;
    use super::settlement::obligations;
    let subject = &observed.subject_ref;
    let debts = set_value(&obligations(result, subject, observed).unwrap().ids);
    let failed = &observed.events["failed_commit"];
    for (domain, source, stages) in [
        (
            Domain::M,
            Source::MongoMajority,
            &[Stage::Before, Stage::Terminal, Stage::Settled][..],
        ),
        (
            Domain::R,
            Source::Runtime,
            &[Stage::Before, Stage::Terminal, Stage::Settled][..],
        ),
        (
            Domain::K,
            Source::K8sOperator,
            &[Stage::Before, Stage::Terminal, Stage::Settled][..],
        ),
        (
            Domain::N,
            Source::NyxidAudit,
            &[Stage::Before, Stage::Followup, Stage::Settled][..],
        ),
        (
            Domain::G,
            Source::CmaegAudit,
            &[Stage::Before, Stage::Settled][..],
        ),
    ] {
        for &stage in stages {
            let mut record = reconciliation(subject.as_str(), domain, stage, source);
            let time = observed.events["external_settled"]
                .at
                .mono_ns
                .unwrap()
                .get()
                - SECOND;
            let witness = if domain == Domain::M && stage == Stage::Terminal {
                failed.clone()
            } else if domain == Domain::K && stage == Stage::Terminal {
                observed.events["pod_absence_confirmed"].clone()
            } else {
                event(time, source, record.reconcile_id.as_str())
            };
            record.witness = witness.witness.clone();
            let mut fields = match domain {
                Domain::M => vec![
                    ("owner_slots", integer(1)),
                    ("owner_limit", integer(2)),
                    ("retiring_homes", integer(0)),
                    ("transaction_duration_ns", state("1000000")),
                    ("transaction_external_io_count", integer(0)),
                    ("sandbox_state", state("Failed")),
                    ("terminal_operation_ref", FactValue::Id(subject.clone())),
                    ("terminal_resource_ref", FactValue::Id(subject.clone())),
                    ("owner_slot_released", FactValue::Bool(true)),
                    ("expected_debt_ids", debts.clone()),
                    ("settled_debt_ids", debts.clone()),
                ],
                Domain::R => vec![
                    ("runtime_present", FactValue::Bool(false)),
                    ("live_pid_count", integer(0)),
                    ("tool_pid_count", integer(0)),
                ],
                Domain::K => vec![
                    ("live_compute_count", integer(0)),
                    ("settled_debt_ids", ids(&[])),
                ],
                Domain::N => vec![
                    ("settled_debt_ids", debts.clone()),
                    ("original_issuance_ref", state("original-issuance")),
                    ("retirement_disposition", state("Revoked")),
                    ("retirement_receipt_ids", ids(&["retirement-receipt"])),
                    ("issuance_ids", ids(&["original-issuance"])),
                    ("issued_key_ref", state("original-key")),
                    ("retired_key_ref", state("original-key")),
                    ("active_key_ids", ids(&[])),
                    ("reservation_ids", ids(&[])),
                ],
                Domain::G => vec![],
            };
            let empty: &[&str] = match domain {
                Domain::M => &[
                    "active_lease_ids",
                    "unfinished_command_ids",
                    "unsettled_debt_ids",
                    "dead_letter_ids",
                ],
                Domain::R => &[
                    "live_workspace_ids",
                    "live_worktree_ids",
                    "live_agent_home_ids",
                    "staging_ids",
                    "running_slot_ids",
                ],
                Domain::K => &["claim_ids", "sandbox_crd_ids", "pod_ids", "pvc_ids"],
                Domain::N => &[],
                Domain::G => &["active_binding_ids", "connection_ids", "consumer_ids"],
            };
            fields.extend(empty.iter().map(|key| (*key, ids(&[]))));
            insert_facts(&mut record.facts, &witness, &fields);
            if domain == Domain::N && stage == Stage::Followup {
                let issuance = event(time - SECOND, Source::NyxidAudit, "actual-issuance");
                insert_facts(
                    &mut record.facts,
                    &issuance,
                    &[
                        ("issuance_ids", ids(&["original-issuance"])),
                        ("issued_key_ref", state("original-key")),
                    ],
                );
            }
            attach(result, record);
        }
    }
}

#[test]
fn warm_requires_original_bundle_and_completed_first_conversation() {
    let mut result = row(CreationVariant::WarmStandard);
    let mut observed = admission_observation(&result.sample.attempts[0], 0);
    let admitted = observed.events["durable_admitted"].clone();
    insert_facts(
        &mut observed.facts,
        &admitted,
        &[
            ("admitted_claim_ref", state("claim")),
            ("admitted_pod_ref", state("pod")),
            ("admitted_pvc_ref", state("pvc")),
            ("admitted_member_ref", state("member")),
        ],
    );
    let started = event(2 * SECOND, Source::Runner, "prompt");
    let finished = event(3 * SECOND, Source::Runner, "completed");
    insert_facts(
        &mut observed.facts,
        &started,
        &[("first_prompt_turn_ref", state("turn"))],
    );
    insert_facts(
        &mut observed.facts,
        &finished,
        &[
            ("completed_turn_ref", state("turn")),
            ("first_prompt_outcome", state("completed")),
            ("first_response_sha256", state(digest().as_str())),
        ],
    );
    observed.events.extend([
        ("first_prompt_started".into(), started.clone()),
        ("first_prompt_completed".into(), finished),
    ]);
    result.sample.events.extend([
        ("durable_admitted".into(), admitted),
        ("first_prompt_started".into(), started),
    ]);
    result.sample.subject_observations.push(observed);
    for stage in [Stage::Before, Stage::Settled] {
        let mut kube = reconciliation("primary", Domain::K, stage, Source::K8sOperator);
        insert_facts(
            &mut kube.facts,
            &event(0, Source::K8sOperator, "kube"),
            &[
                ("claim_ref", state("claim")),
                ("pod_ref", state("pod")),
                ("pvc_ref", state("pvc")),
                ("claim_ids", ids(&["claim"])),
                ("pod_ids", ids(&["pod"])),
                ("pvc_ids", ids(&["pvc"])),
                ("sandbox_crd_ids", ids(&["member"])),
                ("bound_pvc_ids", ids(&["pvc"])),
            ],
        );
        attach(&mut result, kube);
    }
    for (domain, source) in [
        (Domain::M, Source::MongoMajority),
        (Domain::R, Source::Runtime),
    ] {
        let mut record = reconciliation("primary", domain, Stage::Settled, source);
        insert_facts(
            &mut record.facts,
            &event(4 * SECOND, source, "conversation"),
            &[
                ("first_prompt_turn_ref", state("turn")),
                ("first_prompt_outcome", state("completed")),
                ("conversation_sha256", state(digest().as_str())),
                ("agent_state", state("Ready")),
                ("turn_seq_count", integer(1)),
            ],
        );
        attach(&mut result, record);
    }
    assert_eq!(verdict(&result, "original_admission"), Verdict::Pass);
    assert_eq!(verdict(&result, "original_warm_bundle"), Verdict::Pass);
    assert_eq!(verdict(&result, "first_conversation"), Verdict::Pass);
    result.reconciliation[1]
        .facts
        .get_mut("pod_ref")
        .unwrap()
        .value = state("replacement");
    result.reconciliation[1]
        .facts
        .get_mut("pod_ids")
        .unwrap()
        .value = ids(&["replacement"]);
    assert_eq!(verdict(&result, "original_warm_bundle"), Verdict::Fail);
    result.sample.subject_observations[0]
        .facts
        .get_mut("first_prompt_outcome")
        .unwrap()
        .value = state("failed");
    assert_eq!(verdict(&result, "first_conversation"), Verdict::Fail);
}

#[test]
fn failed_creation_rejects_omitted_debt_and_wrong_key_retirement() {
    let mut result = row(CreationVariant::InstallFailure);
    let observed = failed_observation(admission_observation(&result.sample.attempts[0], 0), 0);
    result.sample.events = observed.events.clone();
    result.sample.measurements = observed.measurements.clone();
    result.sample.subject_observations.push(observed.clone());
    add_failed_records(&mut result, &observed);
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Pass);
    assert_eq!(verdict(&result, "exact_external_settlement"), Verdict::Pass);
    let terminal = result
        .reconciliation
        .iter_mut()
        .find(|r| r.authority == Domain::M && r.stage == Stage::Terminal)
        .unwrap();
    terminal.facts.get_mut("expected_debt_ids").unwrap().value = ids(&[]);
    assert_eq!(verdict(&result, "local_atomic_release"), Verdict::Fail);
    let issuer = result
        .reconciliation
        .iter_mut()
        .find(|r| r.authority == Domain::N && r.stage == Stage::Followup)
        .unwrap();
    issuer.facts.get_mut("retired_key_ref").unwrap().value = state("other-key");
    assert_eq!(verdict(&result, "exact_external_settlement"), Verdict::Fail);
}

fn replay_reference(scope: &Id, witness: &Witness, source: &str) -> serde_json::Value {
    serde_json::json!({
        "source": source, "scope": scope.as_str(), "source_ref": witness.source_ref.as_str(),
        "artifact": witness.artifact.sha256.as_str(),
        "locator": witness.artifact.locator.as_ref().map_or("", Id::as_str),
    })
}

fn store_projection(
    result: &mut OperationResult,
    directory: &std::path::Path,
    projection: &serde_json::Value,
) {
    let bytes = serde_json::to_vec(projection).unwrap();
    let path = format!("synthetic/{}-projection.json", result.sample.sample_id);
    std::fs::write(directory.join(&path), &bytes).unwrap();
    result.sample.raw_refs = vec![Artifact {
        path,
        sha256: crate::alv2::evidence::digest(&bytes),
        locator: Some(id("u7_operation_replay")),
    }];
}

fn replay_case(
    variant: CreationVariant,
    ordinal: usize,
    directory: &std::path::Path,
) -> (OperationResult, serde_json::Value) {
    use crate::alv2::evidence::digest as sha;
    use serde_json::json;
    let name = format!("replay-{}-{ordinal}", variant.label());
    let mut result = row(variant);
    result.sample.sample_id = id(&name);
    result.sample.case_id = id(&name);
    result.sample.subjects = vec![subject(&name, SubjectRole::Primary)];
    let first = attempt(&name, 1);
    let mut retry = attempt(&name, 2);
    retry
        .logical_key_sha256
        .clone_from(&first.logical_key_sha256);
    retry.attempt_id = id("retry");
    retry.witness = event(10 * SECOND, Source::Runner, &format!("{name}-retry")).witness;
    let mut observed = admission_observation(&first, 0);
    let admitted = observed.events["durable_admitted"].clone();
    insert_facts(
        &mut observed.facts,
        &admitted,
        &[("original_deadline_ns", state("30000000000"))],
    );
    let terminal_state = if variant.warm() { "Ready" } else { "Active" };
    let kind = if variant.warm() {
        "claim_prepared_sandbox"
    } else {
        "provision_sandbox"
    };
    let receipt = digest();
    insert_facts(
        &mut result.sample.facts,
        &admitted,
        &[
            ("receipt_admission", ids(&[kind, &name, receipt.as_str()])),
            (
                "receipt_transition_1",
                ids(&[&name, receipt.as_str(), "admitted"]),
            ),
        ],
    );
    result.sample.attempts = vec![first, retry];
    result.sample.subject_observations = vec![observed];
    for (domain, source, stages) in [
        (
            Domain::M,
            Source::MongoMajority,
            &[Stage::Before, Stage::Terminal, Stage::Settled][..],
        ),
        (
            Domain::R,
            Source::Runtime,
            &[Stage::Before, Stage::Settled][..],
        ),
        (
            Domain::K,
            Source::K8sOperator,
            &[Stage::Before, Stage::Settled][..],
        ),
        (
            Domain::N,
            Source::NyxidAudit,
            &[Stage::Before, Stage::Settled][..],
        ),
        (
            Domain::G,
            Source::CmaegAudit,
            &[Stage::Before, Stage::Settled][..],
        ),
    ] {
        for &stage in stages {
            let mut rec = reconciliation(&name, domain, stage, source);
            rec.sample_id = result.sample.sample_id.clone();
            rec.case_id = result.sample.case_id.clone();
            if domain == Domain::M && stage == Stage::Terminal {
                let witness = Event {
                    at: rec.witness.at.clone(),
                    witness: rec.witness.clone(),
                };
                insert_facts(
                    &mut result.sample.facts,
                    &witness,
                    &[(
                        "receipt_transition_2",
                        ids(&[
                            &name,
                            receipt.as_str(),
                            "terminal",
                            &name,
                            terminal_state,
                            "202",
                            receipt.as_str(),
                        ]),
                    )],
                );
            }
            attach(&mut result, rec);
        }
    }
    let pin = |witness: &mut Witness| {
        let bytes = witness.artifact.path.as_bytes();
        let path = directory.join(&witness.artifact.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        witness.artifact.sha256 = sha(bytes);
    };
    for attempt in &mut result.sample.attempts {
        pin(&mut attempt.witness);
    }
    for obs in &mut result.sample.subject_observations {
        for event in obs.events.values_mut() {
            pin(&mut event.witness);
        }
        for fact in obs.facts.values_mut() {
            pin(&mut fact.witness);
        }
    }
    for rec in &mut result.reconciliation {
        pin(&mut rec.witness);
        for fact in rec.facts.values_mut() {
            pin(&mut fact.witness);
        }
    }
    for fact in result.sample.facts.values_mut() {
        pin(&mut fact.witness);
    }
    for key in [
        "same_logical_identity",
        "original_deadline_preserved",
        "terminal_receipt_identical",
    ] {
        result
            .sample
            .facts
            .insert(key.into(), fact(FactValue::Bool(true), Source::Runner));
    }
    for key in [
        "duplicate_effect_count",
        "receipt_state_regressions",
        "unauthorized_state_mutation_count",
    ] {
        result
            .sample
            .facts
            .insert(key.into(), fact(integer(0), Source::Runtime));
    }
    let scope = &result.sample.sample_id;
    let record = |domain, stage| {
        result
            .reconciliation
            .iter()
            .find(|r| r.authority == domain && r.stage == stage)
            .unwrap()
    };
    let comparison = |domain, source| {
        json!({
            "before": replay_reference(scope, &record(domain, Stage::Before).witness, source),
            "settled": replay_reference(scope, &record(domain, Stage::Settled).witness, source),
        })
    };
    let admitted_ref = replay_reference(
        scope,
        &result.sample.subject_observations[0].events["durable_admitted"].witness,
        "mongo",
    );
    let terminal_ref =
        replay_reference(scope, &record(Domain::M, Stage::Terminal).witness, "mongo");
    let retry_ref = replay_reference(scope, &result.sample.attempts[1].witness, "public_receipt");
    let effects_ref =
        replay_reference(scope, &record(Domain::R, Stage::Settled).witness, "runtime");
    let admission = json!({
        "kind": kind, "operation": name, "receipt": receipt.as_str(), "deadline_ns": 30000000000u64,
        "request": {
            "kind": "public", "key": result.sample.attempts[0].logical_key_sha256.as_ref().unwrap().as_str(),
            "request_sha256": receipt.as_str(),
        },
    });
    let terminal = json!({
        "operation": name, "receipt": receipt.as_str(), "resource": name, "state": terminal_state,
        "status": 202, "body_sha256": receipt.as_str(),
    });
    let projection = json!({
        "case_id": name,
        "original": {"evidence": admitted_ref, "value": admission},
        "retries": [{"evidence": retry_ref, "value": admission}],
        "settled": {"evidence": terminal_ref, "value": terminal},
        "terminal_replays": [{"evidence": retry_ref, "value": terminal}],
        "history": [
            {"evidence": admitted_ref, "value": {"position": 1, "operation": name, "receipt": receipt.as_str(), "phase": {"state": "admitted"}}},
            {"evidence": terminal_ref, "value": {"position": 2, "operation": name, "receipt": receipt.as_str(), "phase": {"state": "terminal", "detail": terminal}}},
        ],
        "effects": {"evidence": effects_ref, "value": {"operation": name, "effect_ids": ["one-effect"], "unauthorized_state_changed": false}},
        "reconciliation": {
            "mongo": comparison(Domain::M, "mongo"),
            "runtime": comparison(Domain::R, "runtime"),
            "kubernetes": comparison(Domain::K, "operator"),
            "nyxid": comparison(Domain::N, "nyx_id"),
            "gateway": comparison(Domain::G, "gateway"),
        },
        "successor": null, "stale_authority": null, "followup": null,
    });
    store_projection(&mut result, directory, &projection);
    (result, projection)
}

#[test]
fn creation_replay_groups_recompute_deadline_and_terminal_receipt() {
    let temp = tempfile::tempdir().unwrap();
    let mut results = Vec::new();
    let mut projections = Vec::new();
    for variant in [
        CreationVariant::ReplayWarmCreate,
        CreationVariant::ReplayColdCreate,
    ] {
        for ordinal in 1..=3 {
            let (result, projection) = replay_case(variant, ordinal, temp.path());
            results.push(result);
            projections.push(projection);
        }
    }
    let planned: Vec<_> = results
        .iter()
        .map(|result| crate::alv2::types::PlanCase {
            case_id: result.sample.case_id.clone(),
            row_id: result.sample.row,
            variant: result.sample.variant.clone(),
            population: result.sample.population.clone(),
            fixture_id: result.sample.fixture_id.clone(),
            class: result.sample.class,
            ordinal: UInt::new(1).unwrap(),
            max_observation_ns: ns(120 * SECOND),
            expected_fault_kinds: vec![],
            scenario_offset_tolerance_ns: ns(0),
            max_observation_gap_ns: ns(0),
        })
        .collect();
    let check = |results: &[OperationResult]| {
        validate_creation_replays(temp.path(), &planned, results)
            .into_iter()
            .map(|check| check.verdict)
            .collect::<Vec<_>>()
    };
    assert_eq!(check(&results), [Verdict::Pass, Verdict::Pass]);
    projections[0]["retries"][0]["value"]["deadline_ns"] = serde_json::json!(30000000001u64);
    store_projection(&mut results[0], temp.path(), &projections[0]);
    assert_eq!(check(&results), [Verdict::Fail, Verdict::Pass]);
    projections[0]["retries"][0]["value"]["deadline_ns"] = serde_json::json!(30000000000u64);
    store_projection(&mut results[0], temp.path(), &projections[0]);
    projections[3]["terminal_replays"][0]["value"]["body_sha256"] =
        serde_json::json!("b".repeat(64));
    store_projection(&mut results[3], temp.path(), &projections[3]);
    assert_eq!(check(&results), [Verdict::Pass, Verdict::Fail]);
}
