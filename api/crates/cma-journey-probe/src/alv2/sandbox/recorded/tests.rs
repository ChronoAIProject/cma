use super::*;
use crate::alv2::{
    evidence::{
        digest, sample_for_case,
        source::{measurement_claim, ObservationScope},
        tests::{id, ns, stamp},
    },
    sandbox::{
        definitions,
        fixtures::{bind_source, manifest_with_source_clocks, witness, UTC},
    },
    types::{Execution, Measure, MeasureUnit},
};
use serde_json::json;
use std::collections::BTreeMap;

fn retirement_case(case: &Case, root: &Path, acceptance_ns: u128) -> (Manifest, OperationResult) {
    let mut manifest = manifest_with_source_clocks(root);
    let plan = &mut manifest.cases[0];
    plan.row_id = case.row;
    plan.variant = id(case.variant);
    plan.population = id(case.variant);
    plan.class = case.class;
    let mut sample = sample_for_case(
        &manifest,
        &digest(b"manifest"),
        &manifest.cases[0],
        id("retire-sample"),
        &stamp("runner", UTC, Some(0), 1),
        Execution::Completed,
        id("completed"),
    )
    .unwrap();
    sample.subjects.push(Subject {
        subject_ref: id("sandbox"),
        role: SubjectRole::Primary,
        owner_ref: id("owner"),
        resource_ref: id("sandbox"),
        operation_ref: Some(id("retirement-operation")),
        parent_ref: None,
        original_request_sha256: Some(digest(b"retirement-request")),
    });
    let scope = ObservationScope::for_sample(&manifest, &sample, sample.subjects.clone());
    for (name, source, at) in [
        ("dispatch", Source::Runner, 0),
        ("seal_commit", Source::MongoMajority, 10_000_000),
        ("api_return", Source::Runner, acceptance_ns),
        ("pod_absence_confirmed", Source::K8sOperator, 10_000_000_000),
        ("pvc_release", Source::K8sOperator, 11_000_000_000),
        ("external_settled", Source::MongoMajority, 12_000_000_000),
        ("retired_commit", Source::MongoMajority, 24_000_000_000),
        ("terminal", Source::Runner, 25_000_000_000),
    ] {
        let mut witness = witness(name, source, at);
        let event_at = witness.at.clone();
        bind_source(
            root,
            &scope,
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
    for (name, end, value) in [
        ("api", "api_return", acceptance_ns),
        ("full", "terminal", 25_000_000_000),
    ] {
        let mut measure = Measure {
            value: ns(value),
            unit: MeasureUnit::Ns,
            start: sample.events["dispatch"].clone(),
            end: sample.events[end].clone(),
            witness: witness(name, Source::Runner, value),
        };
        let claim = measurement_claim(&measure);
        bind_source(
            root,
            &scope,
            &mut measure.witness,
            BTreeMap::from([(format!("measure:{name}"), claim)]),
        );
        sample.measurements.insert(name.into(), measure);
    }
    (
        manifest,
        OperationResult {
            sample,
            faults: vec![],
            reconciliation: vec![],
        },
    )
}

#[test]
fn recorded_retirement_uses_separate_acceptance_and_finality_events() {
    for (class, variant, acceptance_ns, expected) in [
        (
            CaseClass::Sla,
            "retire_active",
            50_000_000,
            Ok(RetirementTimes {
                api: Duration::from_millis(50),
                full: Duration::from_secs(25),
            }),
        ),
        (
            CaseClass::Fault,
            "retire_paused",
            49_999_999,
            Ok(RetirementTimes {
                api: Duration::from_nanos(49_999_999),
                full: Duration::from_secs(25),
            }),
        ),
        (
            CaseClass::Fault,
            "retire_paused",
            50_000_000,
            Err(Finding::Failed("retire_fault_acceptance_lt_50ms")),
        ),
    ] {
        let case = definitions()
            .iter()
            .find(|case| case.variant == variant && case.class == class)
            .unwrap();
        let bundle = tempfile::tempdir().unwrap();
        let root = bundle.path();
        let (manifest, mut result) = retirement_case(case, root, acceptance_ns);
        assert_eq!(
            validate_imported_retirement_times(case, &manifest, &result, root),
            expected,
            "{variant} at {acceptance_ns} ns",
        );

        let scope =
            ObservationScope::for_sample(&manifest, &result.sample, result.sample.subjects.clone());
        let mut wrong_full = result.sample.measurements["api"].clone();
        wrong_full.witness = witness("full", Source::Runner, acceptance_ns);
        let claim = measurement_claim(&wrong_full);
        bind_source(
            root,
            &scope,
            &mut wrong_full.witness,
            BTreeMap::from([("measure:full".into(), claim)]),
        );
        result.sample.measurements.insert("full".into(), wrong_full);
        assert_eq!(
            validate_imported_retirement_times(case, &manifest, &result, root),
            Err(Finding::Failed("full")),
        );
    }
}
