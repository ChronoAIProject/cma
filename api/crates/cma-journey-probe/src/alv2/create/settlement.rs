//! Independent resource and credential observations for failed creations.

use crate::alv2::reconcile::{combine, no_residue, retained};
use crate::alv2::types::{
    Coverage, Domain, FactValue, Id, OperationResult, Reconcile, ReconcileStatus, Source, Stage,
    SubjectRole, Verdict,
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
    let source_matches = |source| match domain {
        Domain::M => source == Source::MongoMajority,
        Domain::R => {
            source == Source::Runtime
                || (source == Source::K8sOperator
                    && selected
                        .facts
                        .get("runtime_present")
                        .is_some_and(|fact| fact.value == FactValue::Bool(false)))
        }
        Domain::K => source == Source::K8sOperator,
        Domain::N => source == Source::NyxidAudit,
        Domain::G => source == Source::CmaegAudit,
    };
    (candidates.next().is_none()
        && selected.coverage == Coverage::Complete
        && selected.status == ReconcileStatus::Observed
        && selected.facts.get("inventory_complete")?.value == FactValue::Bool(true)
        && source_matches(selected.witness.source)
        && selected
            .facts
            .values()
            .all(|fact| source_matches(fact.witness.source)))
    .then_some(selected)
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

/// Recompute the candidate's immutable compensation identity from the
/// synthetic sandbox identity and originating fence in the admission record.
/// The producer supplies exact synthetic identifiers, never hashes of aliases.
fn debt_key(resource: &Id, fence: i64, kind: &str) -> Option<Id> {
    use sha2::{Digest, Sha256};
    let input = format!("cma:v2:debt:{}:{kind}:{fence}", resource.as_str());
    Id::new(format!("{:x}", Sha256::digest(input.as_bytes()))).ok()
}

pub(super) struct Obligations<'a> {
    pub ids: std::collections::BTreeSet<Id>,
    credential: Option<Id>,
    home: Option<Id>,
    issuance: Option<&'a FactValue>,
}

pub(super) fn obligations<'a>(
    result: &'a OperationResult,
    subject: &Id,
    observed: &'a crate::alv2::types::SubjectObservation,
) -> Option<Obligations<'a>> {
    use super::identity::witnessed;
    let subject = result
        .sample
        .subjects
        .iter()
        .find(|s| &s.subject_ref == subject)?;
    let admitted = observed.events.get("durable_admitted")?;
    let fencing = observed.events.get("rollback_entered")?;
    let FactValue::Int(fence) = witnessed(&observed.facts, "originating_fence", admitted)? else {
        return None;
    };
    let fence = fence.get();
    if fence <= 0
        || admitted.witness.source != Source::MongoMajority
        || fencing.witness.source != Source::MongoMajority
        || witnessed(&observed.facts, "admitted_resource_ref", admitted)?
            != &FactValue::Id(subject.resource_ref.clone())
        || witnessed(&observed.facts, "rollback_operation_ref", fencing)?
            != &FactValue::Id(subject.operation_ref.clone()?)
    {
        return None;
    }
    // Managed mint guards exist from admission, including attempts that never
    // actually issued a key. Home release depends on durable rollback custody.
    let credential = match witnessed(&observed.facts, "managed_credential", admitted)? {
        FactValue::Bool(true) => Some(debt_key(&subject.resource_ref, fence, "credential_revoke")?),
        FactValue::Bool(false) => None,
        _ => return None,
    };
    let issuance = if credential.is_some() {
        let issuance = witnessed(&observed.facts, "original_issuance_ref", admitted)?;
        if !matches!(issuance, FactValue::Id(_)) {
            return None;
        }
        Some(issuance)
    } else {
        None
    };
    let home = match witnessed(&observed.facts, "home_release_required", fencing)? {
        FactValue::Bool(true) => {
            let allocation = observed.events.get("home_allocation_observed")?;
            let target = witnessed(&observed.facts, "home_allocation_ref", allocation)?;
            if allocation.witness.source != Source::K8sOperator
                || !matches!(target, FactValue::Id(_))
                || target != witnessed(&observed.facts, "rollback_home_ref", fencing)?
            {
                return None;
            }
            Some(debt_key(
                &subject.resource_ref,
                fence,
                "home_storage_release",
            )?)
        }
        FactValue::Bool(false) => None,
        _ => return None,
    };
    let ids = credential.iter().chain(home.iter()).cloned().collect();
    Some(Obligations {
        ids,
        credential,
        home,
        issuance,
    })
}

pub(super) fn exact_settlement(
    result: &OperationResult,
    subject: &Id,
    obligations: &Obligations<'_>,
) -> Option<bool> {
    use super::identity::fact_set;
    use std::collections::BTreeSet;
    let mongo = record(result, subject, Domain::M, Stage::Settled)?;
    let kube = record(result, subject, Domain::K, Stage::Settled)?;
    let issuer = record(result, subject, Domain::N, Stage::Followup)?;
    let settled = record(result, subject, Domain::N, Stage::Settled)?;
    if fact_set(mongo, "settled_debt_ids")? != obligations.ids
        || fact_set(kube, "settled_debt_ids")? != obligations.home.iter().cloned().collect()
        || fact_set(issuer, "settled_debt_ids")? != obligations.credential.iter().cloned().collect()
        || fact_set(settled, "settled_debt_ids")?
            != obligations.credential.iter().cloned().collect()
    {
        return Some(false);
    }
    let Some(issuance) = obligations.issuance else {
        return Some(
            fact_set(issuer, "retirement_receipt_ids")?.is_empty()
                && fact_set(settled, "retirement_receipt_ids")?.is_empty(),
        );
    };
    let FactValue::Id(issuance_id) = issuance else {
        return Some(false);
    };
    let receipts = fact_set(issuer, "retirement_receipt_ids")?;
    let retirement = issuer.facts.get("retirement_receipt_ids")?;
    let disposition_fact = issuer.facts.get("retirement_disposition")?;
    let issuance_fact = issuer.facts.get("original_issuance_ref")?;
    if retirement.witness.source != Source::NyxidAudit
        || retirement.witness != disposition_fact.witness
        || retirement.witness != issuance_fact.witness
    {
        return Some(false);
    }
    let disposition = &disposition_fact.value;
    let claimed_issuance = &issuance_fact.value;
    if receipts.len() != 1
        || receipts != fact_set(settled, "retirement_receipt_ids")?
        || claimed_issuance != issuance
        || claimed_issuance != &settled.facts.get("original_issuance_ref")?.value
        || disposition != &settled.facts.get("retirement_disposition")?.value
    {
        return Some(false);
    }
    let issuances = fact_set(issuer, "issuance_ids")?;
    Some(match disposition {
        FactValue::Id(value) if value.as_str() == "Revoked" => {
            let issued = issuer.facts.get("issued_key_ref")?;
            let retired = issuer.facts.get("retired_key_ref")?;
            let FactValue::Id(key_id) = &issued.value else {
                return Some(false);
            };
            issuances == BTreeSet::from([issuance_id.clone()])
                && issued.witness.source == Source::NyxidAudit
                && issued.witness == issuer.facts.get("issuance_ids")?.witness
                && issued.witness.artifact != retirement.witness.artifact
                && retired.witness == retirement.witness
                && issued.value == retired.value
                && issued.value == settled.facts.get("retired_key_ref")?.value
                && !fact_set(settled, "active_key_ids")?.contains(key_id)
        }
        FactValue::Id(value) if value.as_str() == "NoIssuance" => {
            issuances.is_empty() && fact_set(settled, "issuance_ids")?.is_empty()
        }
        _ => false,
    })
}
