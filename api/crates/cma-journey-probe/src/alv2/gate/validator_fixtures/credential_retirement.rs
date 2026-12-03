use super::{fixture, materialize_clocks, planned_matrix, reconciliation::record};
use crate::alv2::{
    evidence::{
        digest, sample_for_case,
        source::{fault_claim, measurement_claim, reconcile_claim, ObservationScope, SourceRecord},
    },
    gate::{case_report, coverage},
    idempotency::PROJECTION_LOCATOR,
    types::{
        Domain, Event, Execution, Fact, FactValue, Fault, FaultKind, FaultPhase, FaultStatus,
        Manifest, Measure, MeasureUnit, OperationResult, PlanCase, Reconcile, Row, Sample, Source,
        Stage, Subject, SubjectRole, Verdict, Witness,
    },
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

#[test]
fn f51_original_no_issuance_and_atomic_local_release_settle_independently() {
    assess_retirement(&["retained-key"], "original-issuance", None);
}

#[test]
fn f52_extra_active_key_and_wrong_issuance_each_fail() {
    assess_retirement(
        &["retained-key", "extra-key"],
        "original-issuance",
        Some("credential_inventory_or_extra_charge"),
    );
    assess_retirement(
        &["retained-key"],
        "other-issuance",
        Some("original_issuance_receipt"),
    );
}

fn assess_retirement(settled_keys: &[&str], receipt_issuance: &str, failure: Option<&str>) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut bundle = planned_matrix(&coverage::registered_cases(), Some(Row::Row833));
    let manifest = &mut bundle.manifest;
    materialize_clocks(
        root,
        manifest,
        &[
            ("runner", Source::Runner),
            ("issuer", Source::Operator),
            ("mongo", Source::MongoMajority),
            ("runtime", Source::Runtime),
            ("k8s", Source::K8sOperator),
            ("nyxid", Source::NyxidAudit),
            ("gateway", Source::CmaegAudit),
        ],
    );
    let case = manifest
        .cases
        .iter()
        .find(|case| case.variant.as_str() == "delayed_credential_retirement")
        .unwrap();
    let mut sample = sample_for_case(
        manifest,
        &digest(&serde_json::to_vec(manifest).unwrap()),
        case,
        fixture::id("delayed-retirement"),
        &fixture::stamp("runner", "2026-01-01T00:00:04Z", Some(4_000_000_000), 1),
        Execution::Completed,
        fixture::id("observed"),
    )
    .unwrap();
    let operation = "retire-fixture";
    sample.subjects.push(Subject {
        subject_ref: fixture::id("sandbox"),
        role: SubjectRole::Primary,
        owner_ref: manifest.fixtures[0].owner_ref.clone(),
        resource_ref: fixture::id("sandbox"),
        operation_ref: Some(fixture::id(operation)),
        parent_ref: None,
        original_request_sha256: Some(digest(b"original retirement")),
    });
    let scope = ObservationScope::for_sample(manifest, &sample, sample.subjects.clone());
    let receipts = |obligation: &str, receipt: &str| {
        (0..10)
            .map(|ordinal| {
                json!({
                    "attempt": format!("{obligation}-delivery-{ordinal}"),
                    "operation": operation,
                    "obligation": obligation,
                    "receipt": receipt,
                    "applied": ordinal == 0,
                })
            })
            .collect::<Vec<_>>()
    };
    let (reconciliation, comparisons) =
        inventories(root, &scope, &mut sample, settled_keys, receipt_issuance);
    let (fault, begin, end) = observe_issuer(root, &scope, manifest, case, &mut sample);
    let projection = json!({
        "scope": scope.sample_id,
        "fixture": projection_ref(&end.witness, "operator", &scope),
        "fixture_kind": "issuer_delayed",
        "reconciliation": comparisons,
        "model": null,
        "trial": {
            "kind": "compensation",
            "observations": {
                "local": {
                    "evidence": comparisons["mongo"]["settled"],
                    "value": {
                        "operation": operation, "obligation": "owner-slot", "receipt": "slot-receipt",
                        "release_transaction": "local-retirement",
                        "terminal_or_accept_transaction": "local-retirement",
                        "slots": [1, 2, 1], "admitted_slots": 2,
                        "observations": receipts("owner-slot", "slot-receipt"),
                    },
                },
                "credential": {
                    "evidence": comparisons["nyxid"]["settled"],
                    "value": {
                        "operation": operation, "original_issuance": "original-issuance",
                        "receipt_issuance": receipt_issuance, "receipt": "credential-receipt",
                        "disposition": "no_issuance", "active_keys_before": ["retained-key"],
                        "active_keys_settled": settled_keys, "extra_charge_or_reservation_count": 0,
                        "observations": receipts("original-issuance", "credential-receipt"),
                    },
                },
                "delayed": {
                    "configured_delay_ns": 3_000_000_000_u64,
                    "attempted_issuance": "original-issuance",
                    "observation": {"start": counter(&begin, &scope), "end": counter(&end, &scope)},
                },
            },
        },
    });
    let mut reference = fixture::artifact(PROJECTION_LOCATOR);
    let bytes = serde_json::to_vec(&projection).unwrap();
    fs::write(root.join(&reference.path), &bytes).unwrap();
    reference.sha256 = digest(&bytes);
    sample.raw_refs.push(reference);
    let result = OperationResult {
        sample,
        faults: vec![fault],
        reconciliation,
    };
    let mut checks = Vec::new();
    assert_eq!(
        case_report::assess(root, manifest, case, &result, &mut checks),
        failure.map_or(Verdict::Pass, |_| Verdict::Fail),
        "{checks:?}"
    );
    assert_eq!(
        checks
            .iter()
            .filter(|check| check.verdict != Verdict::Pass)
            .map(|check| check.reason_code.as_str())
            .collect::<Vec<_>>(),
        failure.into_iter().collect::<Vec<_>>()
    );
}

fn inventories(
    root: &Path,
    scope: &ObservationScope,
    sample: &mut Sample,
    settled_keys: &[&str],
    receipt_issuance: &str,
) -> (Vec<Reconcile>, serde_json::Map<String, Value>) {
    let mut comparisons = serde_json::Map::new();
    let mut reconciliation = Vec::new();
    let local_projection = json!({
        "local_release_attempts": 10, "local_release_effect_count": 1,
        "local_slot_delta": 0, "negative_slot_observations": 0,
        "same_transaction_slot_release": true,
    });
    let extra_keys = settled_keys.len() - 1;
    let credential_projection = json!({
        "credential_retirement_attempts": 10, "credential_retirement_effect_count": 1,
        "credential_retirement_disposition": "NoIssuance",
        "active_key_delta": extra_keys, "leaked_active_keys": extra_keys,
    });
    for (domain, authority, producer, projection_source) in [
        (Domain::M, "mongo", "mongo", "mongo"),
        (Domain::R, "runtime", "runtime", "runtime"),
        (Domain::K, "kubernetes", "k8s", "operator"),
        (Domain::N, "nyxid", "nyxid", "nyx_id"),
        (Domain::G, "gateway", "gateway", "gateway"),
    ] {
        let mut stages = BTreeMap::new();
        for (stage, name) in [(Stage::Before, "before"), (Stage::Settled, "settled")] {
            let mut row = record(sample, domain, stage);
            row.witness.source_ref = fixture::id(producer);
            let (utc, ns) = match stage {
                Stage::Before => ("2026-01-01T00:00:00Z", 0),
                _ => ("2026-01-01T00:00:04Z", 4_000_000_000),
            };
            row.witness.at = fixture::stamp(producer, utc, Some(ns), 1);
            row.utc = row.witness.at.utc.clone();
            row.mono_ns = row.witness.at.mono_ns.unwrap();
            let mut facts = match (domain, stage) {
                (Domain::M, Stage::Before) => json!({"owner_slots": 1}),
                (Domain::M, Stage::Settled) => json!({
                    "owner_slots": 1, "admitted_slots": 2, "owner_slot_released": true,
                    "release_transaction": "local-retirement",
                }),
                (Domain::N, Stage::Before) => json!({"active_key_ids": ["retained-key"]}),
                (Domain::N, Stage::Settled) => json!({
                    "active_key_ids": settled_keys,
                    "retirement_receipt_ids": ["credential-receipt"],
                    "original_issuance": "original-issuance",
                    "receipt_issuance": receipt_issuance,
                    "disposition": "NoIssuance",
                }),
                _ => json!({}),
            };
            let projection = match (domain, stage) {
                (Domain::M, Stage::Settled) => local_projection.as_object(),
                (Domain::N, Stage::Settled) => credential_projection.as_object(),
                _ => None,
            };
            if let Some(projected) = projection {
                facts.as_object_mut().unwrap().extend(projected.clone());
            }
            for (key, value) in facts.as_object().unwrap() {
                row.facts.insert(
                    key.clone(),
                    Fact {
                        value: serde_json::from_value(value.clone()).unwrap(),
                        witness: row.witness.clone(),
                    },
                );
            }
            let mut claims = BTreeMap::from([(
                format!("reconcile:{}", row.reconcile_id),
                reconcile_claim(&row),
            )]);
            claims.extend(row.facts.iter().map(|(name, fact)| {
                (
                    format!("fact:{name}"),
                    serde_json::to_value(&fact.value).unwrap(),
                )
            }));
            write_source(root, scope, &mut row.witness, claims);
            for fact in row.facts.values_mut() {
                fact.witness = row.witness.clone();
            }
            if let Some(projected) = projection {
                for name in projected.keys() {
                    sample.facts.insert(name.clone(), row.facts[name].clone());
                }
            }
            stages.insert(name, projection_ref(&row.witness, projection_source, scope));
            sample.reconcile_ids.push(row.reconcile_id.clone());
            reconciliation.push(row);
        }
        comparisons.insert(authority.into(), json!(stages));
    }
    (reconciliation, comparisons)
}

fn observe_issuer(
    root: &Path,
    scope: &ObservationScope,
    manifest: &Manifest,
    case: &PlanCase,
    sample: &mut Sample,
) -> (Fault, Event, Event) {
    let begin = timing_event(
        root,
        scope,
        "issuer_begin",
        ("issuer", Source::Operator),
        "2026-01-01T00:00:00Z",
        1,
    );
    let mut end = timing_event(
        root,
        scope,
        "issuer_end",
        ("issuer", Source::Operator),
        "2026-01-01T00:00:03Z",
        3_000_000_001,
    );
    let fault_id = fixture::id("delayed-issuer");
    let mut fault = Fault {
        schema_version: sample.schema_version,
        run_id: sample.run_id.clone(),
        manifest_sha256: sample.manifest_sha256.clone(),
        case_id: case.case_id.clone(),
        sample_id: sample.sample_id.clone(),
        fault_id: fault_id.clone(),
        kind: FaultKind::IssuerDelayed,
        subject_refs: vec![sample.subjects[0].subject_ref.clone()],
        operator_ref: manifest.operator_ref.clone(),
        scope_ref: fixture::id("scope"),
        fixture_ref: case.fixture_id.clone(),
        status: FaultStatus::Observed,
        begin: begin.clone(),
        observed: Some(end.clone()),
        end: Some(end.clone()),
        outcome_code: fixture::id("delayed-issuance-observed"),
        evidence_refs: vec![],
        restoration_ref: None,
        row: case.row_id,
        utc: end.at.utc.clone(),
        mono_ns: end.at.mono_ns.unwrap(),
        action: fixture::id("controlled-issuer-delay"),
        phase: FaultPhase::Final,
    };
    let claims = BTreeMap::from([
        (format!("fault:{fault_id}"), fault_claim(&fault)),
        ("event:issuer_end".into(), json!({"event_at": end.at})),
        ("fact:late_issuance_witnessed".into(), json!(true)),
    ]);
    write_source(root, scope, &mut end.witness, claims);
    fault.observed = Some(end.clone());
    fault.end = Some(end.clone());
    fault.evidence_refs.push(end.witness.artifact.clone());
    sample.fault_ids.push(fault_id);
    sample.events.insert("issuer_begin".into(), begin.clone());
    sample.events.insert("issuer_end".into(), end.clone());
    sample.facts.insert(
        "late_issuance_witnessed".into(),
        Fact {
            value: FactValue::Bool(true),
            witness: end.witness.clone(),
        },
    );
    record_duration(root, scope, sample, "observed_delay", &begin, &end);
    let dispatch = timing_event(
        root,
        scope,
        "dispatch",
        ("runner", Source::Runner),
        "2026-01-01T00:00:00Z",
        0,
    );
    let terminal = timing_event(
        root,
        scope,
        "terminal",
        ("runner", Source::Runner),
        "2026-01-01T00:00:04Z",
        4_000_000_000,
    );
    record_duration(root, scope, sample, "e2e", &dispatch, &terminal);
    sample.events.insert("dispatch".into(), dispatch);
    sample.events.insert("terminal".into(), terminal);
    (fault, begin, end)
}

fn projection_ref(witness: &Witness, source: &str, scope: &ObservationScope) -> Value {
    json!({
        "source": source,
        "source_ref": witness.source_ref,
        "artifact": witness.artifact.sha256,
        "locator": witness.artifact.locator,
        "scope": scope.sample_id,
    })
}

fn counter(event: &Event, scope: &ObservationScope) -> Value {
    json!({
        "witness": projection_ref(&event.witness, "operator", scope),
        "clock_id": event.at.clock_id,
        "ticks_ns": u64::try_from(event.at.mono_ns.unwrap().get()).unwrap(),
    })
}

fn timing_event(
    root: &Path,
    scope: &ObservationScope,
    name: &str,
    (clock, source): (&str, Source),
    utc: &str,
    ns: u128,
) -> Event {
    let at = fixture::stamp(clock, utc, Some(ns), 1);
    let mut witness = Witness {
        source,
        source_ref: fixture::id(clock),
        at: at.clone(),
        artifact: fixture::artifact(name),
    };
    let claim = BTreeMap::from([(format!("event:{name}"), json!({"event_at": at}))]);
    write_source(root, scope, &mut witness, claim);
    Event { at, witness }
}

fn record_duration(
    root: &Path,
    scope: &ObservationScope,
    sample: &mut Sample,
    name: &str,
    start: &Event,
    end: &Event,
) {
    assert_eq!(start.at.clock_id, end.at.clock_id);
    let elapsed = end.at.mono_ns.unwrap().get() - start.at.mono_ns.unwrap().get();
    let mut measure = Measure {
        value: fixture::ns(elapsed),
        unit: MeasureUnit::Ns,
        start: start.clone(),
        end: end.clone(),
        witness: end.witness.clone(),
    };
    measure.witness.artifact = fixture::artifact(&format!("{name}-measure"));
    let claim = measurement_claim(&measure);
    write_source(
        root,
        scope,
        &mut measure.witness,
        BTreeMap::from([(format!("measure:{name}"), claim)]),
    );
    sample.measurements.insert(name.into(), measure);
}

fn write_source(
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
    fs::write(root.join(&witness.artifact.path), &bytes).unwrap();
    witness.artifact.sha256 = digest(&bytes);
}
