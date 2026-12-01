//! Independent resource and credential observations for failed creations.

use crate::alv2::reconcile::{combine, no_residue, retained};
use crate::alv2::types::{
    Domain, FactValue, Id, OperationResult, Reconcile, Source, Stage, SubjectRole, Verdict,
};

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

pub(super) fn no_failed_residue(result: &OperationResult, subject: &Id) -> Option<bool> {
    let mongo = record(result, subject, Domain::M, Stage::Settled)?;
    let runtime = record(result, subject, Domain::R, Stage::Settled)?;
    let kube = record(result, subject, Domain::K, Stage::Settled)?;
    let keys_before = record(result, subject, Domain::N, Stage::Before)?;
    let keys_after = record(result, subject, Domain::N, Stage::Settled)?;
    let gateway_before = record(result, subject, Domain::G, Stage::Before)?;
    let gateway_after = record(result, subject, Domain::G, Stage::Settled)?;
    let runtime_absent = runtime.facts.get("runtime_present")?.value == FactValue::Bool(false)
        && matches!(
            runtime.witness.source,
            Source::Runtime | Source::K8sOperator
        );
    let verdict = combine([
        no_residue(
            mongo,
            &[
                ("active_lease_ids", &[]),
                ("unfinished_command_ids", &[]),
                ("unsettled_debt_ids", &[]),
                ("dead_letter_ids", &[]),
            ],
            &[],
        ),
        no_residue(
            kube,
            &[
                ("claim_ids", &[]),
                ("sandbox_crd_ids", &[]),
                ("pod_ids", &[]),
                ("pvc_ids", &[]),
            ],
            &["live_compute_count"],
        ),
        no_residue(
            runtime,
            &[
                ("live_workspace_ids", &[]),
                ("live_worktree_ids", &[]),
                ("live_agent_home_ids", &[]),
                ("staging_ids", &[]),
                ("running_slot_ids", &[]),
            ],
            &["live_pid_count", "tool_pid_count"],
        ),
        retained(
            keys_before,
            keys_after,
            &["active_key_ids", "reservation_ids"],
        ),
        retained(
            gateway_before,
            gateway_after,
            &["active_binding_ids", "connection_ids", "consumer_ids"],
        ),
        if runtime_absent {
            Verdict::Pass
        } else {
            Verdict::Fail
        },
    ]);
    match verdict {
        Verdict::Pass => Some(true),
        Verdict::Fail => Some(false),
        Verdict::Blocked => None,
    }
}
