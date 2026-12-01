use super::*;
use crate::alv2::{
    evidence::{
        digest, sample_for_case,
        source::{fault_claim, measurement_claim, reconcile_claim, ObservationScope},
        tests::{id, ns},
    },
    reconcile::DOMAINS,
    sandbox::{
        definitions,
        fixtures::{bind_source, manifest_with_source_clocks, witness_for_clock},
    },
    types::{
        CaseClass, Coverage, Execution, Fact, FactItem, Fault, FaultKind, FaultPhase, FaultStatus,
        Int, Measure, MeasureUnit, PlanCase, Reconcile, ReconcileStatus, Sample, Sha, Subject,
        Witness,
    },
};
use serde_json::json;
use std::collections::BTreeMap;

fn bind_reconciliation(root: &Path, scope: &ObservationScope, record: &mut Reconcile) {
    let mut claims = BTreeMap::from([(
        format!("reconcile:{}", record.reconcile_id),
        reconcile_claim(record),
    )]);
    claims.extend(
        record
            .facts
            .iter()
            .map(|(key, fact)| (format!("fact:{key}"), json!(fact.value))),
    );
    bind_source(root, scope, &mut record.witness, claims);
    for fact in record.facts.values_mut() {
        fact.witness = record.witness.clone();
    }
}

fn ids(values: &[&str]) -> FactValue {
    FactValue::Array(values.iter().map(|value| FactItem::Id(id(value))).collect())
}

fn value(s: &str) -> FactValue {
    FactValue::Id(id(s))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PauseInventoryMutation {
    None,
    ResidualOriginalPod,
    ReplacedPvc,
}

/// Build F49/F50 from the frozen Pause case and the caller's calibrated source clocks.
pub(crate) fn pause_inventory_fixture(
    root: &Path,
    manifest: &Manifest,
    manifest_sha256: &Sha,
    plan: &PlanCase,
    sample_id: Id,
    mutation: PauseInventoryMutation,
) -> OperationResult {
    assert_eq!(plan.variant.as_str(), "pause_three_active");
    assert_eq!(plan.class, CaseClass::Fault);
    let reference = |label: &str| format!("{sample_id}-{label}");
    let witness = |label: &str, source, at| {
        let clock = manifest
            .clocks
            .iter()
            .find(|clock| clock.source == source)
            .unwrap();
        witness_for_clock(&reference(label), clock, at)
    };
    let fixture = manifest
        .fixtures
        .iter()
        .find(|fixture| fixture.fixture_id == plan.fixture_id)
        .unwrap();
    let mut sample = sample_for_case(
        manifest,
        manifest_sha256,
        plan,
        sample_id.clone(),
        &witness("dispatch", Source::Runner, 0).at,
        Execution::Completed,
        id("completed"),
    )
    .unwrap();
    sample.subjects = ["sandbox", "agent-1", "agent-2", "agent-3"]
        .into_iter()
        .map(|reference| Subject {
            subject_ref: id(&format!("{sample_id}-{reference}")),
            role: if reference == "sandbox" {
                SubjectRole::Primary
            } else {
                SubjectRole::Child
            },
            owner_ref: fixture.owner_ref.clone(),
            resource_ref: id(reference),
            operation_ref: Some(id(&format!("{sample_id}-pause-operation"))),
            parent_ref: (reference != "sandbox").then(|| id(&format!("{sample_id}-sandbox"))),
            original_request_sha256: Some(digest(sample_id.as_str().as_bytes())),
        })
        .collect();
    let has_residue = mutation == PauseInventoryMutation::ResidualOriginalPod;
    let settled_home = if mutation == PauseInventoryMutation::ReplacedPvc {
        "replacement-home"
    } else {
        "original-home"
    };
    let sample_scope = ObservationScope::for_sample(manifest, &sample, sample.subjects.clone());
    for (name, source, at) in [
        ("dispatch", Source::Runner, 0),
        ("durable_admitted", Source::MongoMajority, 1_000_000),
        ("sandbox_paused", Source::MongoMajority, 1_000_000_000),
        ("pod_absence_confirmed", Source::K8sOperator, 2_000_000_000),
    ] {
        let mut witness = witness(name, source, at);
        let event_at = witness.at.clone();
        bind_source(
            root,
            &sample_scope,
            &mut witness,
            BTreeMap::from([(format!("event:{name}"), json!({"event_at": event_at}))]),
        );
        sample.events.insert(
            name.into(),
            Event {
                at: event_at,
                witness,
            },
        );
    }
    let mut measure = Measure {
        value: ns(2_000_000_000),
        unit: MeasureUnit::Ns,
        start: sample.events["dispatch"].clone(),
        end: sample.events["pod_absence_confirmed"].clone(),
        witness: witness("measure", Source::Runner, 2_000_000_000),
    };
    let claim = measurement_claim(&measure);
    bind_source(
        root,
        &sample_scope,
        &mut measure.witness,
        BTreeMap::from([("measure:e2e".into(), claim)]),
    );
    sample.measurements.insert("e2e".into(), measure);
    for (key, value) in [
        ("eligible_child_count", FactValue::Int(Int::new(3).unwrap())),
        ("paused_child_count", FactValue::Int(Int::new(3).unwrap())),
        (
            "live_pod_count",
            FactValue::Int(Int::new(i64::from(has_residue)).unwrap()),
        ),
        ("pvc_bound", FactValue::Bool(true)),
        (
            "pvc_capacity_bytes",
            FactValue::Int(Int::new(68_719_476_736).unwrap()),
        ),
        ("pvc_access_mode", value("RWOP")),
        ("original_pvc_ref", value("original-home")),
        ("final_pvc_ref", value(settled_home)),
        ("idle_eligibility_observed", FactValue::Bool(false)),
        ("sandbox_state_after", value("paused")),
    ] {
        let mut witness = witness(key, Source::Runner, 2_000_000_000);
        bind_source(
            root,
            &sample_scope,
            &mut witness,
            BTreeMap::from([(format!("fact:{key}"), json!(value))]),
        );
        sample.facts.insert(key.into(), Fact { value, witness });
    }

    let mut records = Vec::new();
    for subject in &sample.subjects {
        let scope = ObservationScope::for_sample(manifest, &sample, vec![subject.clone()]);
        for stage in [Stage::Before, Stage::Terminal, Stage::Settled] {
            for domain in DOMAINS {
                let source = match domain {
                    Domain::M => Source::MongoMajority,
                    Domain::R => Source::Runtime,
                    Domain::K => Source::K8sOperator,
                    Domain::N => Source::NyxidAudit,
                    Domain::G => Source::CmaegAudit,
                };
                let record_label = format!("{}-{domain:?}-{stage:?}", subject.resource_ref);
                let witness = witness(&record_label, source, 2_000_000_000);
                let before = stage == Stage::Before;
                let mut facts = BTreeMap::from([("inventory_complete", FactValue::Bool(true))]);
                let primary = subject.role == SubjectRole::Primary;
                let mut excluded_refs = Vec::new();
                match (domain, primary) {
                    (Domain::M, true) => facts.extend([
                        (
                            "sandbox_state",
                            value(if before { "active" } else { "paused" }),
                        ),
                        ("agent_ids", ids(&["agent-1", "agent-2", "agent-3"])),
                    ]),
                    (Domain::M, false) => {
                        facts.insert(
                            "agent_state",
                            value(if before { "working" } else { "paused" }),
                        );
                    }
                    (Domain::K, true) => {
                        excluded_refs.push(id("unrelated-spare"));
                        let pod_present = before || (stage == Stage::Settled && has_residue);
                        let home = if stage == Stage::Settled {
                            settled_home
                        } else {
                            "original-home"
                        };
                        facts.extend([
                            (
                                "pod_ids",
                                if pod_present {
                                    ids(&["original-pod"])
                                } else {
                                    ids(&[])
                                },
                            ),
                            ("warm_spare_ids", ids(&["unrelated-spare"])),
                            ("pvc_ref", value(home)),
                            ("bound_pvc_ids", ids(&[home])),
                            (
                                "pvc_capacity_bytes",
                                FactValue::Int(Int::new(68_719_476_736).unwrap()),
                            ),
                            ("pvc_access_mode", value("RWOP")),
                            (
                                "live_compute_count",
                                FactValue::Int(Int::new(i64::from(pod_present)).unwrap()),
                            ),
                        ]);
                    }
                    (Domain::N, true) => facts.extend([
                        ("active_key_ids", ids(&["existing-key"])),
                        ("issuance_ids", ids(&["original-issuance"])),
                        ("reservation_ids", ids(&[])),
                    ]),
                    (Domain::G, true) => facts.extend([
                        ("channel_ids", ids(&[])),
                        ("connection_ids", ids(&[])),
                        ("consumer_ids", ids(&[])),
                        ("active_binding_ids", ids(&[])),
                    ]),
                    _ => {}
                };
                let record_id = id(&reference(&record_label));
                sample.reconcile_ids.push(record_id.clone());
                let mut record = Reconcile {
                    schema_version: sample.schema_version,
                    run_id: sample.run_id.clone(),
                    manifest_sha256: sample.manifest_sha256.clone(),
                    case_id: sample.case_id.clone(),
                    sample_id: sample.sample_id.clone(),
                    reconcile_id: record_id,
                    subject_ref: subject.subject_ref.clone(),
                    stage,
                    coverage: Coverage::Complete,
                    scope_ref: id("scope"),
                    witness: witness.clone(),
                    included_refs: vec![subject.resource_ref.clone()],
                    excluded_refs,
                    facts: facts
                        .into_iter()
                        .map(|(key, value)| {
                            (
                                key.into(),
                                Fact {
                                    value,
                                    witness: witness.clone(),
                                },
                            )
                        })
                        .collect(),
                    row: sample.row,
                    utc: witness.at.utc.clone(),
                    mono_ns: ns(2_000_000_000),
                    authority: domain,
                    status: ReconcileStatus::Observed,
                    expected: BTreeMap::new(),
                    observed: BTreeMap::new(),
                };
                bind_reconciliation(root, &scope, &mut record);
                records.push(record);
            }
        }
    }

    let fault = activity_receipt(
        root,
        manifest,
        &sample,
        witness("three-active", Source::Runtime, 0),
    );
    sample.fault_ids.push(fault.fault_id.clone());
    OperationResult {
        sample,
        faults: vec![fault],
        reconciliation: records,
    }
}

fn activity_receipt(root: &Path, manifest: &Manifest, sample: &Sample, witness: Witness) -> Fault {
    let affected: Vec<_> = sample
        .subjects
        .iter()
        .filter(|subject| subject.role == SubjectRole::Child)
        .cloned()
        .collect();
    let scope = ObservationScope::for_sample(manifest, sample, affected.clone());
    let event = Event {
        at: witness.at.clone(),
        witness,
    };
    let mut fault = Fault {
        schema_version: sample.schema_version,
        run_id: sample.run_id.clone(),
        manifest_sha256: sample.manifest_sha256.clone(),
        case_id: sample.case_id.clone(),
        sample_id: sample.sample_id.clone(),
        fault_id: id(&format!("{}-activity", sample.sample_id)),
        kind: FaultKind::ControlledAgentActivity,
        operator_ref: manifest.operator_ref.clone(),
        scope_ref: id("pause-activity"),
        fixture_ref: sample.fixture_id.clone(),
        status: FaultStatus::Observed,
        begin: event.clone(),
        observed: Some(event),
        end: None,
        outcome_code: id("three_agents_working"),
        evidence_refs: vec![],
        restoration_ref: None,
        row: sample.row,
        utc: sample.utc.clone(),
        mono_ns: sample.mono_ns,
        action: id("controlled_agent_activity"),
        phase: FaultPhase::Final,
        subject_refs: affected
            .into_iter()
            .map(|subject| subject.subject_ref)
            .collect(),
    };
    let mut claims = BTreeMap::from([(format!("fault:{}", fault.fault_id), fault_claim(&fault))]);
    claims.insert(
        "event:three_active".into(),
        json!({"event_at": fault.begin.at}),
    );
    bind_source(root, &scope, &mut fault.begin.witness, claims);
    fault.observed = Some(fault.begin.clone());
    fault
        .evidence_refs
        .push(fault.begin.witness.artifact.clone());
    fault
}

#[test]
fn independent_pause_inventory_detects_residual_pod_and_replacement_home() {
    use crate::alv2::sandbox::{pause_inventory_fixture, PauseInventoryMutation};

    for (mutation, expected) in [
        (PauseInventoryMutation::None, vec![]),
        (
            PauseInventoryMutation::ResidualOriginalPod,
            vec![Finding::Failed("pause_original_compute_absent")],
        ),
        (
            PauseInventoryMutation::ReplacedPvc,
            vec![Finding::Failed("original_pvc_retained")],
        ),
    ] {
        let bundle = tempfile::tempdir().unwrap();
        let root = bundle.path();
        let mut manifest = manifest_with_source_clocks(root);
        let case = definitions()
            .iter()
            .find(|entry| entry.variant == "pause_three_active")
            .unwrap();
        let plan = &mut manifest.cases[0];
        plan.row_id = case.row;
        plan.variant = id(case.variant);
        plan.population = id(case.variant);
        plan.class = case.class;
        plan.expected_fault_kinds = case.expected_fault_kinds.to_vec();
        let mut result = pause_inventory_fixture(
            root,
            &manifest,
            &digest(b"manifest"),
            &manifest.cases[0],
            id("sample"),
            mutation,
        );
        assert_eq!(
            validate_imported_pause(case, &manifest, &result, root),
            expected
        );
        if mutation != PauseInventoryMutation::None {
            let sample_scope = ObservationScope::for_sample(
                &manifest,
                &result.sample,
                result.sample.subjects.clone(),
            );
            let (key, stale_value) = match mutation {
                PauseInventoryMutation::ResidualOriginalPod => {
                    let subject = &result.sample.subjects[0];
                    let settled = result
                        .reconciliation
                        .iter_mut()
                        .find(|record| {
                            record.subject_ref == subject.subject_ref
                                && record.authority == Domain::K
                                && record.stage == Stage::Settled
                        })
                        .unwrap();
                    // The Pod identities still prove the residue after the count is understated.
                    let zero = FactValue::Int(Int::new(0).unwrap());
                    settled.facts.get_mut("live_compute_count").unwrap().value = zero.clone();
                    let scope = ObservationScope::for_sample(
                        &manifest,
                        &result.sample,
                        vec![subject.clone()],
                    );
                    bind_reconciliation(root, &scope, settled);
                    ("live_pod_count", zero)
                }
                PauseInventoryMutation::ReplacedPvc => ("final_pvc_ref", value("original-home")),
                PauseInventoryMutation::None => unreachable!(),
            };
            let fact = result.sample.facts.get_mut(key).unwrap();
            fact.value = stale_value;
            bind_source(
                root,
                &sample_scope,
                &mut fact.witness,
                BTreeMap::from([(format!("fact:{key}"), json!(fact.value))]),
            );
            let mut expected = expected;
            expected.push(Finding::Failed(key));
            assert_eq!(
                validate_imported_pause(case, &manifest, &result, root),
                expected
            );
        }
    }
}
