use super::*;
use crate::alv2::{
    evidence::{
        digest, sample_for_case,
        source::ObservationScope,
        tests::{artifact, id, ns, stamp, uint},
    },
    sandbox::{
        definitions,
        fixtures::{
            bind_reconciliation, bind_source, manifest_with_source_clocks, witness, write_artifact,
            UTC,
        },
    },
    types::{Execution, Int},
};
use serde_json::json;
use std::collections::BTreeMap;

fn rollback_case(
    root: &Path,
    physical_at: u128,
    physical_uncertainty: u128,
    terminal_at: u128,
) -> (Manifest, OperationResult, CausalScope) {
    let mut manifest = manifest_with_source_clocks(root);
    let case = definitions()
        .iter()
        .find(|case| case.variant == "revive_pending_timeout")
        .unwrap();
    let plan = &mut manifest.cases[0];
    plan.row_id = case.row;
    plan.variant = id(case.variant);
    plan.population = id(case.variant);
    plan.class = case.class;
    plan.expected_fault_kinds = case.expected_fault_kinds.to_vec();
    let mut sample = sample_for_case(
        &manifest,
        &digest(b"manifest"),
        &manifest.cases[0],
        id("rollback-sample"),
        &stamp("runner", UTC, Some(0), 1),
        Execution::Completed,
        id("completed"),
    )
    .unwrap();
    let subject = Subject {
        subject_ref: id("sandbox"),
        role: SubjectRole::Primary,
        owner_ref: id("owner"),
        resource_ref: id("sandbox"),
        operation_ref: Some(id("revive-operation")),
        parent_ref: None,
        original_request_sha256: Some(digest(b"revive-request")),
    };
    let scope = CausalScope {
        candidate_commit: manifest.candidate_commit.clone(),
        run_id: sample.run_id.clone(),
        manifest_sha256: sample.manifest_sha256.clone(),
        case_id: sample.case_id.clone(),
        sample_id: sample.sample_id.clone(),
        subject_ref: subject.subject_ref.clone(),
        operation_ref: subject.operation_ref.clone().unwrap(),
        generation: uint(7),
        fence: uint(11),
    };
    sample.subjects.push(subject.clone());
    let observation = ObservationScope::for_sample(&manifest, &sample, vec![subject]);
    for (name, source, at, uncertainty) in [
        ("rollback_entered", Source::MongoMajority, 11, 1),
        (
            "pod_absence_confirmed",
            Source::K8sOperator,
            physical_at,
            physical_uncertainty,
        ),
        ("rollback_commit", Source::MongoMajority, terminal_at, 1),
    ] {
        let mut witness = witness(name, source, at);
        witness.at.uncertainty_ns = ns(uncertainty);
        let at = witness.at.clone();
        bind_source(
            root,
            &observation,
            &mut witness,
            BTreeMap::from([(format!("event:{name}"), json!({"event_at": at}))]),
        );
        sample.events.insert(name.into(), Event { at, witness });
    }
    let witness = witness("revive-terminal-mongo", Source::MongoMajority, terminal_at);
    let mut terminal = Reconcile {
        schema_version: sample.schema_version,
        run_id: sample.run_id.clone(),
        manifest_sha256: sample.manifest_sha256.clone(),
        case_id: sample.case_id.clone(),
        sample_id: sample.sample_id.clone(),
        reconcile_id: id("revive-terminal"),
        subject_ref: scope.subject_ref.clone(),
        stage: Stage::Terminal,
        coverage: Coverage::Complete,
        scope_ref: id("revive-scope"),
        witness: witness.clone(),
        included_refs: vec![id("sandbox")],
        excluded_refs: vec![],
        facts: BTreeMap::from([
            (
                "generation".into(),
                Fact {
                    value: FactValue::Int(Int::new(7).unwrap()),
                    witness: witness.clone(),
                },
            ),
            (
                "op_fence".into(),
                Fact {
                    value: FactValue::Int(Int::new(11).unwrap()),
                    witness,
                },
            ),
        ]),
        row: sample.row,
        utc: sample.events["rollback_commit"].at.utc.clone(),
        mono_ns: ns(terminal_at),
        authority: Domain::M,
        status: ReconcileStatus::Observed,
        expected: BTreeMap::new(),
        observed: BTreeMap::new(),
    };
    bind_reconciliation(root, &observation, &mut terminal);
    sample.reconcile_ids.push(terminal.reconcile_id.clone());
    (
        manifest,
        OperationResult {
            sample,
            faults: vec![],
            reconciliation: vec![terminal],
        },
        scope,
    )
}

fn causal_receipt(root: &Path, scope: &CausalScope, result: &OperationResult) -> Artifact {
    let proof = witness("rollback-causal-proof", Source::MongoMajority, 20);
    let mut artifact = artifact("rollback-causal-receipt");
    let receipt = json!({
        "scope": scope,
        "predecessor": result.sample.events["pod_absence_confirmed"].witness.artifact,
        "successor": result.sample.events["rollback_commit"].witness.artifact,
        "source": proof.source,
        "source_ref": proof.source_ref,
        "at": proof.at
    });
    write_artifact(root, &mut artifact, &serde_json::to_vec(&receipt).unwrap());
    artifact
}

#[test]
fn recorded_rollback_enforces_authority_scoped_causal_order() {
    for (physical_at, physical_uncertainty, terminal_at, expected) in [
        (14, 1, 17, Ok(())),
        (15, 2, 17, Err(Finding::Blocked("sandbox_rollback_order"))),
        (14, 1, 11, Err(Finding::Failed("sandbox_rollback_order"))),
    ] {
        let bundle = tempfile::tempdir().unwrap();
        let root = bundle.path();
        let (manifest, result, scope) =
            rollback_case(root, physical_at, physical_uncertainty, terminal_at);
        assert_eq!(
            validate_imported_rollback(&manifest, &result, root, &scope.subject_ref, [None, None]),
            expected,
        );
    }

    let bundle = tempfile::tempdir().unwrap();
    let root = bundle.path();
    let (manifest, mut result, scope) = rollback_case(root, 15, 2, 17);
    let receipt = causal_receipt(root, &scope, &result);
    result.sample.raw_refs.push(receipt.clone());
    assert_eq!(
        validate_imported_rollback(
            &manifest,
            &result,
            root,
            &scope.subject_ref,
            [None, Some(&receipt)],
        ),
        Ok(()),
    );

    let mut foreign = scope.clone();
    foreign.fence = uint(12);
    let receipt = causal_receipt(root, &foreign, &result);
    result.sample.raw_refs = vec![receipt.clone()];
    assert_eq!(
        validate_imported_rollback(
            &manifest,
            &result,
            root,
            &scope.subject_ref,
            [None, Some(&receipt)],
        ),
        Err(Finding::Failed("sandbox_rollback_causal_receipt")),
    );
}
