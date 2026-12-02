//! Shared reconciliation over independently witnessed scoped observations.
use super::{
    evidence::{causal_order, sample_latency, CausalScope, Elapsed, VerifiedCausalProof},
    types::*,
};
use std::collections::{BTreeMap, BTreeSet};

pub const DOMAINS: [Domain; 5] = [Domain::M, Domain::R, Domain::K, Domain::N, Domain::G];

#[derive(Clone, Debug, PartialEq)]
pub struct ReconcileReport {
    pub verdict: Verdict,
    pub checks: BTreeMap<(Id, Domain, Stage), Verdict>,
}

pub fn combine(verdicts: impl IntoIterator<Item = Verdict>) -> Verdict {
    verdicts
        .into_iter()
        .fold(Verdict::Pass, |combined, next| match (combined, next) {
            (Verdict::Fail, _) | (_, Verdict::Fail) => Verdict::Fail,
            (Verdict::Blocked, _) | (_, Verdict::Blocked) => Verdict::Blocked,
            _ => Verdict::Pass,
        })
}

fn source(domain: Domain, actual: Source) -> bool {
    match domain {
        Domain::M => actual == Source::MongoMajority,
        Domain::R => matches!(actual, Source::Runtime | Source::K8sOperator),
        Domain::K => actual == Source::K8sOperator,
        Domain::N => actual == Source::NyxidAudit,
        Domain::G => actual == Source::CmaegAudit,
    }
}

fn record_complete(record: &Reconcile) -> Verdict {
    if !source(record.authority, record.witness.source) {
        return Verdict::Fail;
    }
    if record.coverage != Coverage::Complete || record.status != ReconcileStatus::Observed {
        return Verdict::Blocked;
    }
    if record
        .facts
        .values()
        .any(|fact| !source(record.authority, fact.witness.source))
    {
        return Verdict::Fail;
    }
    if record.authority == Domain::R
        && record.witness.source == Source::K8sOperator
        && record.facts.get("runtime_present").map(|f| &f.value) != Some(&FactValue::Bool(false))
    {
        return Verdict::Fail;
    }
    match record
        .facts
        .get("inventory_complete")
        .map(|fact| &fact.value)
    {
        Some(FactValue::Bool(true)) => Verdict::Pass,
        Some(FactValue::Bool(false)) | None => Verdict::Blocked,
        _ => Verdict::Fail,
    }
}

pub fn scope_complete(
    sample: &Sample,
    records: &[Reconcile],
    additional_stages: &[(Domain, Stage)],
) -> ReconcileReport {
    let mut report = ReconcileReport {
        verdict: Verdict::Blocked,
        checks: BTreeMap::new(),
    };
    let requirements: BTreeSet<_> = DOMAINS
        .into_iter()
        .flat_map(|domain| [(domain, Stage::Before), (domain, Stage::Settled)])
        .chain(additional_stages.iter().copied())
        .collect();
    for subject in &sample.subjects {
        for &(domain, stage) in &requirements {
            let mut matches = records.iter().filter(|record| {
                record.subject_ref == subject.subject_ref
                    && record.authority == domain
                    && record.stage == stage
            });
            let verdict = match matches.next() {
                Some(_) if matches.next().is_some() => Verdict::Fail,
                Some(record)
                    if record.sample_id != sample.sample_id
                        || record.case_id != sample.case_id
                        || record.row != sample.row
                        || record.run_id != sample.run_id
                        || record.manifest_sha256 != sample.manifest_sha256 =>
                {
                    Verdict::Fail
                }
                Some(record) => record_complete(record),
                None => Verdict::Blocked,
            };
            report
                .checks
                .insert((subject.subject_ref.clone(), domain, stage), verdict);
        }
    }
    if !report.checks.is_empty() {
        report.verdict = combine(report.checks.values().copied());
    }
    // Each authority must independently witness the scope. Physical absence may be
    // observed by K8s for R, but it needs its own explicit artifact and scope.
    for subject in &sample.subjects {
        let scopes: BTreeSet<_> = records
            .iter()
            .filter(|record| {
                record.subject_ref == subject.subject_ref && record.coverage == Coverage::Complete
            })
            .map(|record| &record.scope_ref)
            .collect();
        if scopes.len() > 1 {
            report.verdict = Verdict::Fail;
        }
        for stage in [
            Stage::Before,
            Stage::Settled,
            Stage::Terminal,
            Stage::Followup,
        ] {
            let mut identities = BTreeSet::new();
            for record in records.iter().filter(|r| {
                r.subject_ref == subject.subject_ref
                    && r.stage == stage
                    && r.coverage == Coverage::Complete
            }) {
                let identity = (
                    &record.witness.artifact.path,
                    &record.witness.artifact.sha256,
                    &record.witness.artifact.locator,
                );
                if !identities.insert(identity) {
                    report.verdict = Verdict::Fail;
                }
            }
        }
    }
    report
}

fn fact<'a>(record: &'a Reconcile, key: &str) -> Option<&'a FactValue> {
    record.facts.get(key).map(|fact| &fact.value)
}

fn check_fact(record: &Reconcile, key: &str, expected: &FactValue) -> Verdict {
    let coverage = record_complete(record);
    if coverage != Verdict::Pass {
        return coverage;
    }
    match fact(record, key) {
        Some(actual) if actual == expected => Verdict::Pass,
        Some(_) => Verdict::Fail,
        None => Verdict::Blocked,
    }
}

pub fn steady(
    records: &[Reconcile],
    stable_states: &[(Domain, &str, Id)],
    allowed_unfinished: &[Id],
) -> Verdict {
    if records.is_empty() {
        return Verdict::Blocked;
    }
    let mut checks = Vec::new();
    for (domain, key, expected) in stable_states {
        checks.push(
            records
                .iter()
                .find(|record| record.authority == *domain && record.stage == Stage::Settled)
                .map_or(Verdict::Blocked, |record| {
                    check_fact(record, key, &FactValue::Id(expected.clone()))
                }),
        );
    }
    for (domain, keys) in [
        (
            Domain::M,
            &[
                "active_lease_ids",
                "unfinished_command_ids",
                "unsettled_debt_ids",
                "dead_letter_ids",
            ][..],
        ),
        (Domain::R, &["staging_ids"][..]),
    ] {
        let Some(record) = records
            .iter()
            .find(|record| record.authority == domain && record.stage == Stage::Settled)
        else {
            checks.push(Verdict::Blocked);
            continue;
        };
        for key in keys {
            let allowed: &[Id] = if *key == "unfinished_command_ids" {
                allowed_unfinished
            } else {
                &[]
            };
            checks.push(subset(record, key, allowed));
        }
    }
    combine(checks)
}

fn ids(record: &Reconcile, key: &str) -> std::result::Result<BTreeSet<Id>, Verdict> {
    let coverage = record_complete(record);
    if coverage != Verdict::Pass {
        return Err(coverage);
    }
    let Some(FactValue::Array(items)) = fact(record, key) else {
        return Err(if fact(record, key).is_none() {
            Verdict::Blocked
        } else {
            Verdict::Fail
        });
    };
    let mut ids = BTreeSet::new();
    for item in items {
        match item {
            FactItem::Id(id) if ids.insert(id.clone()) => {}
            _ => return Err(Verdict::Fail),
        }
    }
    Ok(ids)
}

fn subset(record: &Reconcile, key: &str, allowed: &[Id]) -> Verdict {
    match ids(record, key) {
        Ok(observed) if observed.iter().all(|id| allowed.contains(id)) => Verdict::Pass,
        Ok(_) => Verdict::Fail,
        Err(verdict) => verdict,
    }
}

pub fn retained(before: &Reconcile, settled: &Reconcile, keys: &[&str]) -> Verdict {
    if before.subject_ref != settled.subject_ref
        || before.authority != settled.authority
        || before.scope_ref != settled.scope_ref
        || before.stage != Stage::Before
        || settled.stage != Stage::Settled
    {
        return Verdict::Fail;
    }
    let coverage = combine([record_complete(before), record_complete(settled)]);
    if coverage != Verdict::Pass {
        return coverage;
    }
    if keys.is_empty() {
        return Verdict::Blocked;
    }
    combine(
        keys.iter()
            .map(|key| match (fact(before, key), fact(settled, key)) {
                (Some(FactValue::Array(_)), Some(FactValue::Array(_))) => {
                    match (ids(before, key), ids(settled, key)) {
                        (Ok(a), Ok(b)) if a == b => Verdict::Pass,
                        (Ok(_), Ok(_)) => Verdict::Fail,
                        (Err(a), Err(b)) => combine([a, b]),
                        (Err(v), _) | (_, Err(v)) => v,
                    }
                }
                (Some(a), Some(b)) if a == b => Verdict::Pass,
                (Some(_), Some(_)) => Verdict::Fail,
                _ => Verdict::Blocked,
            }),
    )
}

pub fn unique_effect(
    before: &Reconcile,
    settled: &Reconcile,
    key: &str,
    added: &[Id],
    removed: &[Id],
) -> Verdict {
    if before.subject_ref != settled.subject_ref
        || before.authority != settled.authority
        || before.scope_ref != settled.scope_ref
        || before.stage != Stage::Before
        || settled.stage != Stage::Settled
    {
        return Verdict::Fail;
    }
    match (ids(before, key), ids(settled, key)) {
        (Ok(a), Ok(b)) => {
            let actual_added: BTreeSet<_> = b.difference(&a).collect();
            let actual_removed: BTreeSet<_> = a.difference(&b).collect();
            if actual_added == added.iter().collect() && actual_removed == removed.iter().collect()
            {
                Verdict::Pass
            } else {
                Verdict::Fail
            }
        }
        (Err(a), Err(b)) => combine([a, b]),
        (Err(v), _) | (_, Err(v)) => v,
    }
}

pub fn no_residue(
    record: &Reconcile,
    expected_retained: &[(&str, &[Id])],
    zero_counts: &[&str],
) -> Verdict {
    if record.stage != Stage::Settled {
        return Verdict::Fail;
    }
    if expected_retained.is_empty() && zero_counts.is_empty() {
        return Verdict::Blocked;
    }
    let zero = FactValue::Int(Int::new(0).expect("zero"));
    combine(
        expected_retained
            .iter()
            .map(|(key, expected)| match ids(record, key) {
                Ok(actual) if actual == expected.iter().cloned().collect() => Verdict::Pass,
                Ok(_) => Verdict::Fail,
                Err(v) => v,
            })
            .chain(zero_counts.iter().map(|key| check_fact(record, key, &zero))),
    )
}

/// A validated transaction witness binds each of these observations to the same
/// Mongo commit. The caller supplies the exact expected child/debt facts.
pub fn local_atomic_release(
    before: &Reconcile,
    terminal: &Reconcile,
    transaction: &Artifact,
    expected: &[(&str, FactValue)],
    new_admissions: u64,
) -> Verdict {
    if before.authority != Domain::M
        || terminal.authority != Domain::M
        || before.subject_ref != terminal.subject_ref
        || before.scope_ref != terminal.scope_ref
        || before.stage != Stage::Before
        || terminal.stage != Stage::Terminal
    {
        return Verdict::Fail;
    }
    let coverage = combine([record_complete(before), record_complete(terminal)]);
    if coverage != Verdict::Pass {
        return coverage;
    }
    let terminal_state = expected.iter().find(|(key, _)| *key == "sandbox_state");
    let debt_ids = expected.iter().find(|(key, _)| *key == "expected_debt_ids");
    if terminal_state.is_none() || debt_ids.is_none() {
        return Verdict::Blocked;
    }
    if !matches!(terminal_state, Some((_, FactValue::Id(state))) if state.as_str().eq_ignore_ascii_case("failed") || state.as_str().eq_ignore_ascii_case("retiring"))
        || !matches!(debt_ids, Some((_, FactValue::Array(items))) if items.iter().all(|item| matches!(item, FactItem::Id(_))))
    {
        return Verdict::Fail;
    }
    let mut checks = vec![check_fact(
        terminal,
        "owner_slot_released",
        &FactValue::Bool(true),
    )];
    if &terminal.witness.artifact != transaction {
        checks.push(Verdict::Fail);
    }
    let commit_fact = |key: &str| match terminal.facts.get(key) {
        Some(fact)
            if &fact.witness.artifact == transaction
                && fact.witness.source == Source::MongoMajority =>
        {
            Verdict::Pass
        }
        Some(_) => Verdict::Fail,
        None => Verdict::Blocked,
    };
    for key in [
        "owner_slot_released",
        "owner_slots",
        "owner_limit",
        "retiring_homes",
        "transaction_duration_ns",
        "transaction_external_io_count",
    ] {
        checks.push(commit_fact(key));
    }
    for (key, value) in expected {
        checks.push(check_fact(terminal, key, value));
        checks.push(commit_fact(key));
    }
    // If dependent state is present, callers must explicitly establish its
    // expected disposition instead of passing an empty or partial expectation.
    for key in [
        "workspace_state",
        "worktree_state",
        "agent_state",
        "command_state",
    ] {
        if terminal.facts.contains_key(key)
            && !expected
                .iter()
                .any(|(expected_key, _)| *expected_key == key)
        {
            checks.push(Verdict::Blocked);
        }
    }
    checks.push(check_fact(
        terminal,
        "transaction_external_io_count",
        &FactValue::Int(Int::new(0).expect("zero")),
    ));
    checks.push(match fact(terminal, "transaction_duration_ns") {
        Some(FactValue::Id(value)) => match Ns::try_from(value.as_str().to_owned()) {
            Ok(duration) if duration.get() < 10_000_000 => Verdict::Pass,
            _ => Verdict::Fail,
        },
        Some(_) => Verdict::Fail,
        None => Verdict::Blocked,
    });
    let integer = |record: &Reconcile, key| match fact(record, key) {
        Some(FactValue::Int(value)) => Some(value.get()),
        _ => None,
    };
    checks.push(
        match (
            integer(before, "owner_slots"),
            integer(terminal, "owner_slots"),
            integer(terminal, "owner_limit"),
            integer(terminal, "retiring_homes"),
        ) {
            (Some(a), Some(b), Some(limit), Some(retiring))
                if a >= 0
                    && b >= 0
                    && limit >= 0
                    && b <= limit
                    && retiring >= 0
                    && retiring <= 2 * limit
                    && i128::from(a) - 1 + i128::from(new_admissions) == i128::from(b) =>
            {
                Verdict::Pass
            }
            (Some(_), Some(_), Some(_), Some(_)) => Verdict::Fail,
            _ => Verdict::Blocked,
        },
    );
    combine(checks)
}

/// Require separately witnessed commit, physical quiescence and terminal commit.
pub fn rollback_order(
    fencing: &Event,
    physical: &Event,
    terminal: &Event,
    clocks: &[Clock],
) -> Verdict {
    if fencing.witness.source != Source::MongoMajority
        || terminal.witness.source != Source::MongoMajority
        || !matches!(
            physical.witness.source,
            Source::Runtime | Source::K8sOperator
        )
    {
        return Verdict::Fail;
    }
    combine([(fencing, physical), (physical, terminal)].map(|(a, b)| {
        sample_latency(&a.at, &b.at, clocks).map_or(Verdict::Blocked, Elapsed::strictly_ordered)
    }))
}

/// The same rollback order with independently verified proof-to-commit links
/// for events whose conservative clock intervals overlap.
pub fn rollback_order_with_proofs(
    fencing: &Event,
    physical: &Event,
    terminal: &Event,
    clocks: &[Clock],
    scope: &CausalScope,
    proofs: [Option<&VerifiedCausalProof>; 2],
) -> Verdict {
    if fencing.witness.source != Source::MongoMajority
        || terminal.witness.source != Source::MongoMajority
        || !matches!(
            physical.witness.source,
            Source::Runtime | Source::K8sOperator
        )
    {
        return Verdict::Fail;
    }
    combine([
        causal_order(fencing, physical, clocks, scope, proofs[0]),
        causal_order(physical, terminal, clocks, scope, proofs[1]),
    ])
}

#[cfg(test)]
mod tests {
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
}
