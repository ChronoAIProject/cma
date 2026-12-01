use super::*;
use crate::alv2::{
    evidence::{
        digest, sample_for_case,
        source::{measurement_claim, reconcile_claim, ObservationScope, SourceRecord},
        tests::{artifact, id, manifest, ns, stamp},
    },
    reconcile::DOMAINS,
    sandbox::definitions,
    types::{
        CaseClass, Coverage, Execution, Fact, FactItem, Int, Measure, MeasureUnit, Reconcile,
        ReconcileStatus, Subject, Witness,
    },
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs};

const UTC: &str = "2026-01-01T00:00:00Z";

fn witness(reference: &str, source: Source, at: u128) -> Witness {
    Witness {
        source,
        source_ref: id(reference),
        at: stamp("runner", UTC, Some(at), 1),
        artifact: artifact(reference),
    }
}

fn bind_source(
    root: &Path,
    scope: &ObservationScope,
    witness: &mut Witness,
    claims: BTreeMap<String, Value>,
) {
    let source = SourceRecord {
        locator: witness.artifact.locator.clone().unwrap(),
        scope: scope.clone(),
        source: witness.source,
        source_ref: witness.source_ref.clone(),
        observed_at: witness.at.clone(),
        claims,
    };
    let bytes = serde_json::to_vec(&source).unwrap();
    let target = root.join(&witness.artifact.path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, &bytes).unwrap();
    witness.artifact.sha256 = digest(&bytes);
}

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

#[test]
fn independent_pause_inventory_detects_residual_pod_and_replacement_home() {
    let bundle = tempfile::tempdir().unwrap();
    let root = bundle.path();
    let mut manifest = manifest();
    let case = definitions()
        .iter()
        .find(|entry| entry.variant == "pause_manual" && entry.class == CaseClass::Sla)
        .unwrap();
    let plan = &mut manifest.cases[0];
    plan.row_id = case.row;
    plan.variant = id(case.variant);
    plan.population = id(case.variant);
    let mut sample = sample_for_case(
        &manifest,
        &digest(b"manifest"),
        &manifest.cases[0],
        id("sample"),
        &stamp("runner", UTC, Some(0), 1),
        Execution::Completed,
        id("completed"),
    )
    .unwrap();
    sample.subjects = ["sandbox", "agent-1", "agent-2", "agent-3"]
        .into_iter()
        .map(|reference| Subject {
            subject_ref: id(reference),
            role: if reference == "sandbox" {
                SubjectRole::Primary
            } else {
                SubjectRole::Child
            },
            owner_ref: id("owner"),
            resource_ref: id(reference),
            operation_ref: Some(id("pause-operation")),
            parent_ref: (reference != "sandbox").then(|| id("sandbox")),
            original_request_sha256: None,
        })
        .collect();
    let sample_scope = ObservationScope::for_sample(&manifest, &sample, sample.subjects.clone());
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
        ("live_pod_count", FactValue::Int(Int::new(0).unwrap())),
        ("pvc_bound", FactValue::Bool(true)),
        (
            "pvc_capacity_bytes",
            FactValue::Int(Int::new(68_719_476_736).unwrap()),
        ),
        ("pvc_access_mode", value("RWOP")),
        ("original_pvc_ref", value("original-home")),
        ("final_pvc_ref", value("original-home")),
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
        let scope = ObservationScope::for_sample(&manifest, &sample, vec![subject.clone()]);
        for stage in [Stage::Before, Stage::Terminal, Stage::Settled] {
            for domain in DOMAINS {
                let source = match domain {
                    Domain::M => Source::MongoMajority,
                    Domain::R => Source::Runtime,
                    Domain::K => Source::K8sOperator,
                    Domain::N => Source::NyxidAudit,
                    Domain::G => Source::CmaegAudit,
                };
                let reference = format!("{}-{domain:?}-{stage:?}", subject.subject_ref);
                let witness = witness(&reference, source, 2_000_000_000);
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
                            value(if before { "ready" } else { "paused" }),
                        );
                    }
                    (Domain::K, true) => {
                        excluded_refs.push(id("unrelated-spare"));
                        facts.extend([
                            (
                                "pod_ids",
                                if before {
                                    ids(&["original-pod"])
                                } else {
                                    ids(&[])
                                },
                            ),
                            ("warm_spare_ids", ids(&["unrelated-spare"])),
                            ("pvc_ref", value("original-home")),
                            ("bound_pvc_ids", ids(&["original-home"])),
                            (
                                "pvc_capacity_bytes",
                                FactValue::Int(Int::new(68_719_476_736).unwrap()),
                            ),
                            ("pvc_access_mode", value("RWOP")),
                            (
                                "live_compute_count",
                                FactValue::Int(Int::new(i64::from(before)).unwrap()),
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
                let record_id = id(&reference);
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
                    utc: sample.utc.clone(),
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

    let mut result = OperationResult {
        sample,
        faults: vec![],
        reconciliation: records,
    };
    assert!(validate_imported_pause(case, &manifest, &result, root).is_empty());

    let settled = result
        .reconciliation
        .iter()
        .position(|record| {
            record.subject_ref.as_str() == "sandbox"
                && record.authority == Domain::K
                && record.stage == Stage::Settled
        })
        .unwrap();
    let sandbox_scope = ObservationScope::for_sample(
        &manifest,
        &result.sample,
        vec![result.sample.subjects[0].clone()],
    );
    result.reconciliation[settled]
        .facts
        .get_mut("pod_ids")
        .unwrap()
        .value = ids(&["original-pod"]);
    bind_reconciliation(root, &sandbox_scope, &mut result.reconciliation[settled]);
    assert_eq!(
        validate_imported_pause(case, &manifest, &result, root),
        vec![
            Finding::Failed("pause_original_compute_absent"),
            Finding::Failed("live_pod_count")
        ]
    );
    let record = &mut result.reconciliation[settled];
    record.facts.get_mut("pod_ids").unwrap().value = ids(&[]);
    record.facts.get_mut("pvc_ref").unwrap().value = value("replacement-home");
    record.facts.get_mut("bound_pvc_ids").unwrap().value = ids(&["replacement-home"]);
    bind_reconciliation(root, &sandbox_scope, record);
    assert_eq!(
        validate_imported_pause(case, &manifest, &result, root),
        vec![
            Finding::Failed("original_pvc_retained"),
            Finding::Failed("final_pvc_ref")
        ]
    );
}
