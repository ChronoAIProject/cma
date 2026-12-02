//! Source-ordered commit, settlement and terminal predicates shared by creation checks.
use super::*;

pub(super) fn verdict_result(verdict: Verdict) -> Option<bool> {
    match verdict {
        Verdict::Pass => Some(true),
        Verdict::Fail => Some(false),
        Verdict::Blocked => None,
    }
}

pub(super) fn ordered(first: &Event, last: &Event, clocks: &[Clock]) -> Option<bool> {
    let elapsed = sample_latency(&first.at, &last.at, clocks).ok()?;
    if elapsed.lower_ns >= 0 {
        Some(true)
    } else if elapsed.upper_ns < 0 {
        Some(false)
    } else {
        None
    }
}

pub(super) fn same_commit(events: &BTreeMap<String, Event>) -> Option<bool> {
    let failed = events.get("failed_commit")?;
    let release = events.get("slot_release_commit")?;
    Some(
        failed.witness.source == Source::MongoMajority
            && release.witness.source == Source::MongoMajority
            && failed.witness.source_ref == release.witness.source_ref
            && failed.witness.artifact == release.witness.artifact
            && failed.at == release.at,
    )
}

pub(super) fn fact_count(facts: &BTreeMap<String, Fact>, key: &str) -> Option<i64> {
    match &facts.get(key)?.value {
        FactValue::Int(value) => Some(value.get()),
        _ => None,
    }
}

pub(super) fn atomic_release(
    result: &OperationResult,
    subject: &Id,
    observed: &SubjectObservation,
) -> Option<bool> {
    let failed = observed.events.get("failed_commit")?;
    let before = record(result, subject, Domain::M, Stage::Before)?;
    let terminal = record(result, subject, Domain::M, Stage::Terminal)?;
    let settled = record(result, subject, Domain::M, Stage::Settled)?;
    let slots = fact_count(&before.facts, "owner_slots")?;
    let release = terminal.facts.get("owner_slot_released")?;
    let admitted = observed.events.get("durable_admitted")?;
    let FactValue::Bool(startup_children) =
        witnessed(&observed.facts, "startup_children_admitted", admitted)?
    else {
        return Some(false);
    };
    let FactValue::Bool(startup_command) =
        witnessed(&observed.facts, "startup_command_admitted", admitted)?
    else {
        return Some(false);
    };
    if *startup_command && !*startup_children {
        return Some(false);
    }
    let mut expected = vec![
        ("sandbox_state", state("Failed")),
        ("owner_slots", count(slots)),
        (
            "expected_debt_ids",
            set_value(&obligations(result, subject, observed)?.ids),
        ),
    ];
    for (key, admitted) in [
        ("workspace_state", *startup_children),
        ("worktree_state", *startup_children),
        ("agent_state", *startup_children),
        ("command_state", *startup_command),
    ] {
        if admitted || terminal.facts.contains_key(key) {
            expected.push((key, state(if admitted { "Failed" } else { "absent" })));
        }
    }
    let atomic = verdict_result(local_atomic_release(
        before,
        terminal,
        &failed.witness.artifact,
        &expected,
        1,
    ))?;
    Some(
        atomic
            && release.witness.source_ref == failed.witness.source_ref
            && fact_count(&settled.facts, "owner_slots")? == slots,
    )
}

pub(super) fn strict_order(
    start: &crate::alv2::types::Stamp,
    end: &crate::alv2::types::Stamp,
    clocks: &[Clock],
) -> Option<bool> {
    let elapsed = sample_latency(start, end, clocks).ok()?;
    if elapsed.lower_ns > 0 {
        Some(true)
    } else if elapsed.upper_ns <= 0 {
        Some(false)
    } else {
        None
    }
}

pub(super) fn settled_at(
    result: &OperationResult,
    subject: &Id,
    end: &Event,
    clocks: &[Clock],
) -> Option<bool> {
    if !matches!(end.witness.source, Source::Runner | Source::Operator) {
        return Some(false);
    }
    for (domain, stage) in [
        (Domain::M, Stage::Settled),
        (Domain::K, Stage::Settled),
        (Domain::R, Stage::Settled),
        (Domain::N, Stage::Followup),
        (Domain::N, Stage::Settled),
        (Domain::G, Stage::Settled),
    ] {
        let observed = record(result, subject, domain, stage)?;
        if !stamp_order(&observed.witness.at, &end.at, clocks)? {
            return Some(false);
        }
        for fact in observed.facts.values() {
            if !stamp_order(&fact.witness.at, &end.at, clocks)? {
                return Some(false);
            }
        }
    }
    Some(true)
}

pub(super) fn stamp_order(
    start: &crate::alv2::types::Stamp,
    end: &crate::alv2::types::Stamp,
    clocks: &[Clock],
) -> Option<bool> {
    let elapsed = sample_latency(start, end, clocks).ok()?;
    if elapsed.lower_ns >= 0 {
        Some(true)
    } else if elapsed.upper_ns < 0 {
        Some(false)
    } else {
        None
    }
}

pub(super) fn physical_terminal(
    result: &OperationResult,
    subject: &Id,
    observed: &SubjectObservation,
) -> Option<bool> {
    let kube = record(result, subject, Domain::K, Stage::Terminal)?;
    let runtime = record(result, subject, Domain::R, Stage::Terminal)?;
    let physical = observed.events.get("pod_absence_confirmed")?;
    let fencing = observed.events.get("rollback_entered")?;
    let generation = witnessed(&observed.facts, "rollback_generation", fencing)?;
    Some(
        physical.witness.source == Source::K8sOperator
            && kube.witness == physical.witness
            && matches!(generation, FactValue::Int(_))
            && generation == witnessed(&observed.facts, "physical_generation", physical)?
            && runtime.facts.get("runtime_present")?.value == FactValue::Bool(false)
            && fact_set(kube, "pod_ids")?.is_empty()
            && fact_set(kube, "claim_ids")?.is_empty()
            && fact_set(kube, "sandbox_crd_ids")?.is_empty(),
    )
}

pub(super) fn ordered_group(result: &OperationResult, clocks: &[Clock]) -> Option<bool> {
    use std::collections::BTreeSet;
    let attempts = &result.sample.attempts;
    let keys = attempts
        .iter()
        .map(|attempt| attempt.logical_key_sha256.as_ref())
        .collect::<Option<BTreeSet<_>>>()?;
    let subjects = attempts
        .iter()
        .map(|attempt| &attempt.subject_ref)
        .collect::<BTreeSet<_>>();
    if attempts.len() != 11 || keys.len() != 11 || subjects.len() != 11 {
        return Some(false);
    }
    let mut operation_refs = BTreeSet::new();
    let mut resource_refs = BTreeSet::new();
    for (index, attempt) in attempts.iter().enumerate() {
        let subject = result
            .sample
            .subjects
            .iter()
            .find(|subject| subject.subject_ref == attempt.subject_ref)?;
        let observed = observation(result, &attempt.subject_ref)?;
        let admitted = observed.events.get("durable_admitted")?;
        let terminal = record(result, &attempt.subject_ref, Domain::M, Stage::Terminal)?;
        let expected = if index == 10 { "Active" } else { "Failed" };
        if attempt.ordinal.get() != (index + 1) as u64
            || attempt.http_status == Some(409)
            || !operation_refs.insert(subject.operation_ref.as_ref()?)
            || !resource_refs.insert(&subject.resource_ref)
            || !admission(result, attempt, observed)?
            || !stamp_order(&attempt.dispatch, &admitted.at, clocks)?
            || terminal.facts.get("sandbox_state")?.value != state(expected)
            || terminal.facts.get("terminal_operation_ref")?.value
                != FactValue::Id(subject.operation_ref.clone()?)
            || terminal.facts.get("terminal_resource_ref")?.value
                != FactValue::Id(subject.resource_ref.clone())
        {
            return Some(false);
        }
        if index == 10 {
            let settled = record(result, &attempt.subject_ref, Domain::M, Stage::Settled)?;
            if settled.facts.get("sandbox_state")?.value != state("Active")
                || !stamp_order(&admitted.at, &terminal.witness.at, clocks)?
            {
                return Some(false);
            }
            continue;
        }

        let fencing = observed.events.get("rollback_entered")?;
        let physical = observed.events.get("pod_absence_confirmed")?;
        let failed = observed.events.get("failed_commit")?;
        let external = observed.events.get("external_settled")?;
        let duration = observed.measurements.get("failed_to_settlement")?;
        let elapsed = sample_latency(&failed.at, &external.at, clocks).ok()?;
        if !same_commit(&observed.events)?
            || !stamp_order(&admitted.at, &fencing.at, clocks)?
            || !verdict_result(rollback_order(fencing, physical, failed, clocks))?
            || !physical_terminal(result, &attempt.subject_ref, observed)?
            || !atomic_release(result, &attempt.subject_ref, observed)?
            || !no_failed_residue(result, &attempt.subject_ref)?
            || !exact_settlement(
                result,
                &attempt.subject_ref,
                &obligations(result, &attempt.subject_ref, observed)?,
            )?
            || !settled_at(result, &attempt.subject_ref, external, clocks)?
            || duration.start != *failed
            || duration.end != *external
            || elapsed.lower_ns < 0
            || elapsed.upper_ns > 10_000_000_000
            || u128::try_from(elapsed.upper_ns).ok()? != duration.value.get()
            || !strict_order(&external.at, &attempts[index + 1].dispatch, clocks)?
        {
            return Some(false);
        }
    }
    Some(true)
}
