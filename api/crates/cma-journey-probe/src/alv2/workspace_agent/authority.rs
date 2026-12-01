use super::{
    assessment::{verdict, Evidence},
    predicates::{observe, require, Check, Rejection},
};
use crate::alv2::{reconcile, types::*};
use std::collections::BTreeSet;

pub(super) fn primary<'a>(
    evidence: &'a Evidence<'_>,
    domain: Domain,
    stage: Stage,
) -> Result<&'a Reconcile, Rejection> {
    let subject = evidence.subject(SubjectRole::Primary)?;
    record(evidence, subject, domain, stage)
}

pub(super) fn record<'a>(
    evidence: &'a Evidence<'_>,
    subject: &Subject,
    domain: Domain,
    stage: Stage,
) -> Result<&'a Reconcile, Rejection> {
    let record = observe(
        evidence.record_for(subject, domain, stage),
        "authority_inventory_stage",
    )?;
    let before = observe(
        evidence.record_for(subject, domain, Stage::Before),
        "authority_inventory_before",
    )?;
    if record.coverage != Coverage::Complete || record.status != ReconcileStatus::Observed {
        return Err(Rejection::Missing("authority_inventory_coverage"));
    }
    require(
        record.scope_ref == before.scope_ref
            && record.sample_id == evidence.result.sample.sample_id
            && record.case_id == evidence.result.sample.case_id
            && record.run_id == evidence.result.sample.run_id
            && record.manifest_sha256 == evidence.result.sample.manifest_sha256
            && record.row == evidence.result.sample.row
            && source_is_authority(domain, record.witness.source),
        "authority_inventory_scope",
    )?;
    if field(record, "inventory_complete")?.value != FactValue::Bool(true) {
        return Err(Rejection::Missing("authority_inventory_coverage"));
    }
    if domain == Domain::R && record.witness.source == Source::K8sOperator {
        flag(record, "runtime_present", false)?;
    }
    Ok(record)
}

fn source_is_authority(domain: Domain, source: Source) -> bool {
    match domain {
        Domain::M => source == Source::MongoMajority,
        Domain::R => matches!(source, Source::Runtime | Source::K8sOperator),
        Domain::K => source == Source::K8sOperator,
        Domain::N => source == Source::NyxidAudit,
        Domain::G => source == Source::CmaegAudit,
    }
}

pub(super) fn field<'a>(record: &'a Reconcile, key: &'static str) -> Result<&'a Fact, Rejection> {
    let fact = observe(record.facts.get(key), key)?;
    require(
        source_is_authority(record.authority, fact.witness.source),
        key,
    )?;
    Ok(fact)
}

pub(super) fn id<'a>(record: &'a Reconcile, key: &'static str) -> Result<&'a Id, Rejection> {
    match &field(record, key)?.value {
        FactValue::Id(value) => Ok(value),
        _ => Err(Rejection::Contradicted(key)),
    }
}

pub(super) fn number(record: &Reconcile, key: &'static str) -> Result<u64, Rejection> {
    match field(record, key)?.value {
        FactValue::Int(value) => {
            u64::try_from(value.get()).map_err(|_| Rejection::Contradicted(key))
        }
        _ => Err(Rejection::Contradicted(key)),
    }
}

pub(super) fn flag(record: &Reconcile, key: &'static str, expected: bool) -> Check {
    require(field(record, key)?.value == FactValue::Bool(expected), key)
}

pub(super) fn tuple<'a>(
    record: &'a Reconcile,
    key: &'static str,
) -> Result<Vec<&'a Id>, Rejection> {
    match &field(record, key)?.value {
        FactValue::Array(values) => values
            .iter()
            .map(|value| match value {
                FactItem::Id(id) => Ok(id),
                _ => Err(Rejection::Contradicted(key)),
            })
            .collect(),
        _ => Err(Rejection::Contradicted(key)),
    }
}

pub(super) fn ids<'a>(
    record: &'a Reconcile,
    key: &'static str,
) -> Result<BTreeSet<&'a Id>, Rejection> {
    let values = tuple(record, key)?;
    let unique: BTreeSet<_> = values.iter().copied().collect();
    require(unique.len() == values.len(), key)?;
    Ok(unique)
}

pub(super) fn event_matches(
    evidence: &Evidence<'_>,
    event_key: &'static str,
    record: &Reconcile,
    fact_key: &'static str,
) -> Check {
    let sample = &evidence.result.sample;
    let subject_event = observe(
        sample
            .subject_observations
            .iter()
            .find(|observation| observation.subject_ref == record.subject_ref)
            .and_then(|observation| observation.events.get(event_key)),
        event_key,
    )?;
    let fact = field(record, fact_key)?;
    require(subject_event.witness == fact.witness, event_key)?;
    if let Some(event) = sample.events.get(event_key) {
        // The same source locator can be projected into different evidence scopes.
        require(
            event.at == subject_event.at
                && event.witness.at == subject_event.witness.at
                && event.witness.source == subject_event.witness.source
                && event.witness.source_ref == subject_event.witness.source_ref
                && subject_event.witness.artifact.locator.is_some()
                && event.witness.artifact.locator == subject_event.witness.artifact.locator,
            event_key,
        )?;
    }
    Ok(())
}

pub(super) fn runner_event(evidence: &Evidence<'_>, key: &'static str, identity: &Id) -> Check {
    let event = evidence.event(key)?;
    require(
        event.witness.source == Source::Runner
            && event.witness.artifact.locator.as_ref() == Some(identity),
        key,
    )
}

pub(super) fn coverage(evidence: &Evidence<'_>, case: &PlanCase) -> Check {
    let sample = &evidence.result.sample;
    verdict(
        reconcile::scope_complete(sample, &evidence.result.reconciliation, &[]).verdict,
        "five_authority_reconciliation",
    )?;
    let variant = case.variant.as_str();
    if case.class != CaseClass::Conformance
        && !matches!(
            variant,
            "workspace_create_empty" | "workspace_create_small_repo" | "agent_start" | "turn_admit"
        )
    {
        for domain in [Domain::M, Domain::R, Domain::K] {
            primary(evidence, domain, Stage::Terminal)?;
        }
    }
    Ok(())
}

pub(super) fn unaffected(evidence: &Evidence<'_>, case: &PlanCase) -> Check {
    for subject in &evidence.result.sample.subjects {
        let control = subject.role == SubjectRole::Control;
        let variant = case.variant.as_str();
        for (domain, keys) in [
            (
                Domain::M,
                &[
                    "sandbox_ids",
                    "workspace_ids",
                    "worktree_ids",
                    "agent_ids",
                    "command_ids",
                ][..],
            ),
            (
                Domain::R,
                &[
                    "live_workspace_ids",
                    "live_worktree_ids",
                    "live_agent_home_ids",
                    "session_ids",
                ][..],
            ),
            (Domain::K, &["pod_ids", "claim_ids", "pvc_ids"][..]),
            (
                Domain::N,
                &[
                    "active_key_ids",
                    "issuance_ids",
                    "reservation_ids",
                    "charge_count",
                    "refund_count",
                ][..],
            ),
            (
                Domain::G,
                &["connection_ids", "active_binding_ids", "consumer_ids"][..],
            ),
        ] {
            let related = match domain {
                Domain::M | Domain::R => true,
                Domain::K => matches!(variant, "starting_parent_retire" | "turn_revive_timeout"),
                Domain::N => variant == "starting_parent_retire",
                Domain::G => matches!(
                    variant,
                    "starting_parent_retire"
                        | "agent_delete"
                        | "delete_agent_paused"
                        | "delete_bound_agent"
                ),
            };
            if control || !related {
                let before = record(evidence, subject, domain, Stage::Before)?;
                let settled = record(evidence, subject, domain, Stage::Settled)?;
                verdict(
                    reconcile::retained(before, settled, keys),
                    "unaffected_authority_inventory",
                )?;
            }
        }
    }
    Ok(())
}

pub(super) fn live_fixture(fixture: &Fixture, result: &OperationResult) -> bool {
    fixture.model_mode == ModelMode::Live
        && fixture.provider_ref.is_some()
        && fixture.provider_ref == live_provider_ref(result)
}

fn live_provider_ref(result: &OperationResult) -> Option<Id> {
    let evidence = Evidence {
        result,
        clocks: &[],
    };
    let conversation = evidence.subject(SubjectRole::AffectedOperation).ok()?;
    let record = record(&evidence, conversation, Domain::R, Stage::Followup).ok()?;
    id(record, "live_model_provider_ref").ok().cloned()
}

pub(super) fn live_conversation(evidence: &Evidence<'_>) -> Check {
    let primary = evidence.subject(SubjectRole::Primary)?;
    let conversation = evidence.subject(SubjectRole::AffectedOperation)?;
    require(
        conversation.parent_ref.as_ref() == Some(&primary.subject_ref)
            && conversation.owner_ref == primary.owner_ref,
        "live_conversation_scope",
    )?;
    let operation = observe(
        conversation.operation_ref.as_ref(),
        "live_conversation_operation",
    )?;
    let parent_operation = observe(primary.operation_ref.as_ref(), "primary_operation")?;
    if evidence.result.sample.row == Row::Row814 {
        let turn = record(evidence, primary, Domain::M, Stage::Settled)?;
        require(
            operation == parent_operation
                && tuple(turn, "turn_identity")?
                    == [
                        parent_operation,
                        &primary.resource_ref,
                        &conversation.resource_ref,
                    ],
            "live_conversation_scope",
        )?;
    }
    let mongo = record(evidence, conversation, Domain::M, Stage::Followup)?;
    let runtime = record(evidence, conversation, Domain::R, Stage::Followup)?;
    let lineage = tuple(mongo, "live_conversation_completed")?;
    require(
        lineage == [parent_operation, &conversation.resource_ref, operation],
        "live_conversation_scope",
    )?;
    let output = id(runtime, "live_model_output_sha256")?;
    require(
        Sha::new(output.as_str()).is_ok()
            && output.as_str() != crate::alv2::evidence::digest(b"").as_str()
            && number(runtime, "live_model_output_bytes")? > 0
            && id(mongo, "live_model_output_sha256")? == output
            && id(runtime, "live_model_mode")?.as_str() == "live"
            && field(runtime, "live_model_output_sha256")?.witness.source == Source::Runtime
            && tuple(runtime, "live_conversation_completed")? == lineage,
        "live_model_output",
    )?;
    event_matches(
        evidence,
        "live_conversation_completed",
        mongo,
        "live_conversation_completed",
    )?;
    id(runtime, "live_model_provider_ref")?;
    Ok(())
}
