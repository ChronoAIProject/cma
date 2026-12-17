use super::*;
use crate::alv2::evidence::{
    digest, sample_for_case,
    tests::{id, manifest, stamp, witness},
};

fn sample() -> Sample {
    let manifest = manifest();
    let mut sample = sample_for_case(
        &manifest,
        &digest(b"manifest"),
        &manifest.cases[0],
        id("sample"),
        &stamp("runner", "2026-01-01T00:00:00Z", Some(0), 1),
        Execution::Completed,
        id("complete"),
    )
    .unwrap();
    sample.subjects.push(Subject {
        subject_ref: id("subject"),
        role: SubjectRole::Primary,
        owner_ref: id("owner"),
        resource_ref: id("resource"),
        operation_ref: Some(id("operation")),
        parent_ref: None,
        original_request_sha256: Some(digest(b"request")),
    });
    sample
}

fn record(sample: &Sample, domain: Domain, stage: Stage) -> Reconcile {
    let source = match domain {
        Domain::M => Source::MongoMajority,
        Domain::R => Source::Runtime,
        Domain::K => Source::K8sOperator,
        Domain::N => Source::NyxidAudit,
        Domain::G => Source::CmaegAudit,
    };
    let witness = witness(&format!("{domain:?}-{stage:?}"), source);
    Reconcile {
        schema_version: sample.schema_version,
        run_id: sample.run_id.clone(),
        manifest_sha256: sample.manifest_sha256.clone(),
        case_id: sample.case_id.clone(),
        sample_id: sample.sample_id.clone(),
        reconcile_id: witness.source_ref.clone(),
        subject_ref: sample.subjects[0].subject_ref.clone(),
        stage,
        coverage: Coverage::Complete,
        scope_ref: id("scope"),
        witness: witness.clone(),
        included_refs: vec![],
        excluded_refs: vec![],
        facts: BTreeMap::from([(
            "inventory_complete".into(),
            Fact {
                value: FactValue::Bool(true),
                witness: witness.clone(),
            },
        )]),
        row: sample.row,
        utc: witness.at.utc.clone(),
        mono_ns: witness.at.mono_ns.unwrap(),
        authority: domain,
        status: ReconcileStatus::Observed,
        expected: BTreeMap::new(),
        observed: BTreeMap::new(),
    }
}

#[test]
fn all_five_sources_are_independently_required() {
    let sample = sample();
    let records = DOMAINS
        .into_iter()
        .flat_map(|domain| {
            [
                record(&sample, domain, Stage::Before),
                record(&sample, domain, Stage::Settled),
            ]
        })
        .collect::<Vec<_>>();
    assert_eq!(
        scope_complete(&sample, &records, &[]).verdict,
        Verdict::Pass
    );
    for domain in DOMAINS {
        let partial = records
            .iter()
            .filter(|record| record.authority != domain)
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            scope_complete(&sample, &partial, &[]).verdict,
            Verdict::Blocked
        );
    }
    let mut contradictory = records;
    contradictory[0].witness.source = Source::Runner;
    assert_eq!(
        scope_complete(&sample, &contradictory, &[]).verdict,
        Verdict::Fail
    );
}

#[test]
fn identity_matched_retention_and_atomic_release() {
    let sample = sample();
    let mut before = record(&sample, Domain::M, Stage::Before);
    let mut settled = record(&sample, Domain::M, Stage::Settled);
    let insert = |r: &mut Reconcile, key: &str, value: FactValue| {
        r.facts.insert(
            key.to_owned(),
            Fact {
                value,
                witness: r.witness.clone(),
            },
        );
    };
    let set = |value: &str| FactValue::Array(vec![FactItem::Id(id(value))]);
    insert(&mut before, "sandbox_ids", set("original"));
    insert(&mut settled, "sandbox_ids", set("replacement"));
    assert_eq!(retained(&before, &settled, &["sandbox_ids"]), Verdict::Fail);
    assert_eq!(
        unique_effect(
            &before,
            &settled,
            "sandbox_ids",
            &[id("replacement")],
            &[id("original")]
        ),
        Verdict::Pass
    );
    insert(&mut settled, "sandbox_ids", set("original"));
    assert_eq!(retained(&before, &settled, &["sandbox_ids"]), Verdict::Pass);
    let mut terminal = record(&sample, Domain::M, Stage::Terminal);
    let integer = |number| FactValue::Int(Int::new(number).unwrap());
    insert(&mut before, "owner_slots", integer(2));
    insert(&mut terminal, "owner_slots", integer(1));
    insert(&mut terminal, "owner_limit", integer(3));
    insert(&mut terminal, "retiring_homes", integer(1));
    insert(&mut terminal, "owner_slot_released", FactValue::Bool(true));
    insert(
        &mut terminal,
        "transaction_duration_ns",
        FactValue::Id(id("9999999")),
    );
    insert(&mut terminal, "transaction_external_io_count", integer(0));
    let debts = FactValue::Array(vec![FactItem::Id(id("debt"))]);
    insert(&mut terminal, "expected_debt_ids", debts.clone());
    let state = FactValue::Id(id("Retiring"));
    insert(&mut terminal, "sandbox_state", state.clone());
    assert_eq!(
        local_atomic_release(
            &before,
            &terminal,
            &terminal.witness.artifact,
            &[
                ("sandbox_state", state.clone()),
                ("expected_debt_ids", debts.clone())
            ],
            0
        ),
        Verdict::Pass
    );
    insert(&mut before, "owner_slots", integer(0));
    insert(&mut terminal, "owner_slots", integer(0));
    assert_eq!(
        local_atomic_release(
            &before,
            &terminal,
            &terminal.witness.artifact,
            &[
                ("sandbox_state", state.clone()),
                ("expected_debt_ids", debts.clone())
            ],
            1
        ),
        Verdict::Pass
    );
    insert(&mut before, "owner_slots", integer(2));
    insert(&mut terminal, "owner_slots", integer(1));
    terminal
        .facts
        .get_mut("owner_slots")
        .unwrap()
        .witness
        .artifact = before.witness.artifact.clone();
    let expected = [
        ("sandbox_state", state.clone()),
        ("expected_debt_ids", debts.clone()),
    ];
    assert_eq!(
        local_atomic_release(&before, &terminal, &terminal.witness.artifact, &expected, 0),
        Verdict::Fail
    );
    terminal
        .facts
        .get_mut("owner_slots")
        .unwrap()
        .witness
        .artifact = terminal.witness.artifact.clone();
    assert_eq!(
        local_atomic_release(&before, &terminal, &terminal.witness.artifact, &[], 0),
        Verdict::Blocked
    );
    insert(
        &mut terminal,
        "transaction_duration_ns",
        FactValue::Id(id("10000000")),
    );
    assert_eq!(
        local_atomic_release(&before, &terminal, &terminal.witness.artifact, &expected, 0),
        Verdict::Fail
    );
    insert(
        &mut terminal,
        "transaction_duration_ns",
        FactValue::Id(id("9999999")),
    );
    terminal
        .facts
        .get_mut("sandbox_state")
        .unwrap()
        .witness
        .artifact = before.witness.artifact.clone();
    assert_eq!(
        local_atomic_release(
            &before,
            &terminal,
            &terminal.witness.artifact,
            &[
                ("sandbox_state", state.clone()),
                ("expected_debt_ids", debts.clone())
            ],
            0
        ),
        Verdict::Fail
    );
}
