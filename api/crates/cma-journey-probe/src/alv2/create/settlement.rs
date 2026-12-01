//! Independent resource and credential observations for failed creations.

use crate::alv2::types::{
    Domain, FactItem, FactValue, Id, OperationResult, Reconcile, Source, Stage, SubjectRole,
};
use std::collections::BTreeSet;

pub(super) fn primary_id(result: &OperationResult) -> Option<&Id> {
    let mut subjects = result
        .sample
        .subjects
        .iter()
        .filter(|subject| subject.role == SubjectRole::Primary);
    let primary = subjects.next()?;
    subjects.next().is_none().then_some(&primary.subject_ref)
}

pub(super) fn record<'a>(
    result: &'a OperationResult,
    subject: &Id,
    domain: Domain,
    stage: Stage,
) -> Option<&'a Reconcile> {
    let mut candidates = result.reconciliation.iter().filter(|record| {
        &record.subject_ref == subject
            && record.stage == stage
            && record.authority == domain
            && record.run_id == result.sample.run_id
            && record.case_id == result.sample.case_id
            && record.sample_id == result.sample.sample_id
            && record.row == result.sample.row
            && record.manifest_sha256 == result.sample.manifest_sha256
            && result.sample.reconcile_ids.contains(&record.reconcile_id)
    });
    let selected = candidates.next()?;
    candidates.next().is_none().then_some(selected)
}

fn ids<'a>(record: &'a Reconcile, key: &str) -> Option<BTreeSet<&'a Id>> {
    let FactValue::Array(values) = &record.facts.get(key)?.value else {
        return None;
    };
    let result = values
        .iter()
        .map(|value| match value {
            FactItem::Id(value) => Some(value),
            FactItem::Int(_) => None,
        })
        .collect::<Option<BTreeSet<_>>>()?;
    (result.len() == values.len()).then_some(result)
}

fn same_ids(before: &Reconcile, after: &Reconcile, keys: &[&str]) -> Option<bool> {
    keys.iter()
        .map(|key| Some(ids(before, key)? == ids(after, key)?))
        .collect::<Option<Vec<_>>>()
        .map(|checks| checks.into_iter().all(|check| check))
}

fn empty_ids(after: &Reconcile, keys: &[&str]) -> Option<bool> {
    keys.iter()
        .map(|key| Some(ids(after, key)?.is_empty()))
        .collect::<Option<Vec<_>>>()
        .map(|checks| checks.into_iter().all(|check| check))
}

pub(super) fn no_failed_residue(result: &OperationResult, subject: &Id) -> Option<bool> {
    let mongo = record(result, subject, Domain::M, Stage::Settled)?;
    let runtime = record(result, subject, Domain::R, Stage::Settled)?;
    let kube = record(result, subject, Domain::K, Stage::Settled)?;
    let keys_before = record(result, subject, Domain::N, Stage::Before)?;
    let keys_after = record(result, subject, Domain::N, Stage::Settled)?;
    let gateway_before = record(result, subject, Domain::G, Stage::Before)?;
    let gateway_after = record(result, subject, Domain::G, Stage::Settled)?;
    let runtime_absent = runtime.facts.get("runtime_present")?.value == FactValue::Bool(false)
        && runtime.witness.source == Source::Runtime
        || runtime.witness.source == Source::K8sOperator
            && runtime.facts.get("runtime_present")?.value == FactValue::Bool(false);
    let no_work = empty_ids(
        &mongo,
        &[
            "active_lease_ids",
            "unfinished_command_ids",
            "unsettled_debt_ids",
            "dead_letter_ids",
        ],
    )?;
    let no_compute_or_home = empty_ids(
        kube,
        &["claim_ids", "sandbox_crd_ids", "pod_ids", "pvc_ids"],
    )?;
    let no_live_resources = empty_ids(
        runtime,
        &[
            "live_workspace_ids",
            "live_worktree_ids",
            "live_agent_home_ids",
            "staging_ids",
            "running_slot_ids",
        ],
    )?;
    let no_keys_or_reservations = same_ids(
        keys_before,
        keys_after,
        &["active_key_ids", "reservation_ids"],
    )?;
    let no_binding = same_ids(
        gateway_before,
        gateway_after,
        &["active_binding_ids", "connection_ids", "consumer_ids"],
    )?;
    Some(
        runtime_absent
            && no_work
            && no_compute_or_home
            && no_live_resources
            && no_keys_or_reservations
            && no_binding,
    )
}
