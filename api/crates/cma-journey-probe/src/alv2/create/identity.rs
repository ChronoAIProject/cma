//! Bind creation observations to the original admission and physical identities.

use super::settlement::record;
use crate::alv2::types::{
    Attempt, AttemptOutcome, Domain, Event, Fact, FactItem, FactValue, Id, OperationResult,
    Reconcile, Source, Stage, SubjectObservation,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn observation<'a>(
    result: &'a OperationResult,
    subject: &Id,
) -> Option<&'a SubjectObservation> {
    let mut observations = result
        .sample
        .subject_observations
        .iter()
        .filter(|observation| &observation.subject_ref == subject);
    let observed = observations.next()?;
    observations.next().is_none().then_some(observed)
}

pub(super) fn witnessed<'a>(
    facts: &'a BTreeMap<String, Fact>,
    key: &str,
    event: &Event,
) -> Option<&'a FactValue> {
    let fact = facts.get(key)?;
    (fact.witness == event.witness).then_some(&fact.value)
}

pub(super) fn fact_set(record: &Reconcile, key: &str) -> Option<BTreeSet<Id>> {
    let FactValue::Array(items) = &record.facts.get(key)?.value else {
        return None;
    };
    let values = items
        .iter()
        .map(|item| match item {
            FactItem::Id(value) => Some(value.clone()),
            _ => None,
        })
        .collect::<Option<BTreeSet<_>>>()?;
    (values.len() == items.len()).then_some(values)
}

pub(super) fn set_value(values: &BTreeSet<Id>) -> FactValue {
    FactValue::Array(values.iter().cloned().map(FactItem::Id).collect())
}

pub(super) fn admission(
    result: &OperationResult,
    attempt: &Attempt,
    observed: &SubjectObservation,
) -> Option<bool> {
    let subject = result
        .sample
        .subjects
        .iter()
        .find(|subject| subject.subject_ref == attempt.subject_ref)?;
    let admitted = observed.events.get("durable_admitted")?;
    let facts = &observed.facts;
    let operation = subject.operation_ref.as_ref()?;
    let request = subject.original_request_sha256.as_ref()?;
    let receipt = attempt.receipt_sha256.as_ref()?;
    Some(
        admitted.witness.source == Source::MongoMajority
            && attempt.witness.source == Source::Runner
            && attempt.outcome == AttemptOutcome::Response
            && attempt
                .http_status
                .is_some_and(|status| (200..300).contains(&status))
            && attempt.request_sha256.as_ref() == Some(request)
            && attempt.resource_refs.contains(&subject.resource_ref)
            && witnessed(facts, "admitted_operation_ref", admitted)?
                == &FactValue::Id(operation.clone())
            && witnessed(facts, "admitted_resource_ref", admitted)?
                == &FactValue::Id(subject.resource_ref.clone())
            && witnessed(facts, "admitted_request_sha256", admitted)?
                == &FactValue::Id(Id::new(request.as_str()).ok()?)
            && witnessed(facts, "admission_receipt_sha256", admitted)?
                == &FactValue::Id(Id::new(receipt.as_str()).ok()?)
            && witnessed(facts, "admitted_logical_key_sha256", admitted)?
                == &FactValue::Id(Id::new(attempt.logical_key_sha256.as_ref()?.as_str()).ok()?),
    )
}

pub(super) fn warm_bundle(result: &OperationResult, subject: &Id) -> Option<bool> {
    let prepared = record(result, subject, Domain::K, Stage::Before)?;
    let adopted = record(result, subject, Domain::K, Stage::Settled)?;
    let observed = observation(result, subject)?;
    let admitted = observed.events.get("durable_admitted")?;
    for (reference, set, admission_key) in [
        ("claim_ref", "claim_ids", "admitted_claim_ref"),
        ("pod_ref", "pod_ids", "admitted_pod_ref"),
        ("pvc_ref", "pvc_ids", "admitted_pvc_ref"),
    ] {
        let original = &prepared.facts.get(reference)?.value;
        let FactValue::Id(original_id) = original else {
            return Some(false);
        };
        let original_set = fact_set(prepared, set)?;
        if original != &adopted.facts.get(reference)?.value
            || original != witnessed(&observed.facts, admission_key, admitted)?
            || original_set != BTreeSet::from([original_id.clone()])
            || fact_set(adopted, set)? != original_set
        {
            return Some(false);
        }
    }
    let original_members = fact_set(prepared, "sandbox_crd_ids")?;
    let scoped_pvcs = fact_set(adopted, "pvc_ids")?;
    Some(
        prepared.witness.source == Source::K8sOperator
            && adopted.witness.source == Source::K8sOperator
            && admitted.witness.source == Source::MongoMajority
            && original_members.len() == 1
            && original_members == fact_set(adopted, "sandbox_crd_ids")?
            && original_members.contains(
                match witnessed(&observed.facts, "admitted_member_ref", admitted)? {
                    FactValue::Id(member) => member,
                    _ => return Some(false),
                },
            )
            && fact_set(adopted, "bound_pvc_ids")? == scoped_pvcs,
    )
}

pub(super) fn first_conversation(result: &OperationResult, subject: &Id) -> Option<bool> {
    let observed = observation(result, subject)?;
    let started = observed.events.get("first_prompt_started")?;
    let finished = observed.events.get("first_prompt_completed")?;
    let mongo = record(result, subject, Domain::M, Stage::Settled)?;
    let runtime = record(result, subject, Domain::R, Stage::Settled)?;
    let turn = witnessed(&observed.facts, "first_prompt_turn_ref", started)?;
    let response = witnessed(&observed.facts, "first_response_sha256", finished)?;
    let FactValue::Id(response_digest) = response else {
        return Some(false);
    };
    Some(
        started.witness.source == Source::Runner
            && finished.witness.source == Source::Runner
            && crate::alv2::types::Sha::new(response_digest.as_str().to_owned()).is_ok()
            && matches!(turn, FactValue::Id(_))
            && turn == witnessed(&observed.facts, "completed_turn_ref", finished)?
            && turn == &mongo.facts.get("first_prompt_turn_ref")?.value
            && turn == &runtime.facts.get("first_prompt_turn_ref")?.value
            && witnessed(&observed.facts, "first_prompt_outcome", finished)?
                == &FactValue::Id(Id::new("completed").ok()?)
            && mongo.facts.get("first_prompt_outcome")?.value
                == FactValue::Id(Id::new("completed").ok()?)
            && runtime.facts.get("first_prompt_outcome")?.value
                == FactValue::Id(Id::new("completed").ok()?)
            && response == &mongo.facts.get("conversation_sha256")?.value
            && response == &runtime.facts.get("conversation_sha256")?.value
            && mongo.facts.get("agent_state")?.value == FactValue::Id(Id::new("Ready").ok()?)
            && mongo.facts.get("turn_seq_count")?.value
                == FactValue::Int(crate::alv2::types::Int::new(1).ok()?),
    )
}
