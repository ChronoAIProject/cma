//! Joins workload assertions to the canonical case and authority records.
use std::collections::{BTreeMap, BTreeSet};

use super::super::types::{
    Attempt, AttemptOutcome, Clock, Coverage, Domain, Event, Fact, FactItem, FactValue,
    OperationResult, Reconcile, ReconcileStatus, Sample, Source, Stage, Stamp, Subject,
    SubjectObservation,
};
use super::{
    imported::elapsed_between,
    metrics::{HttpAttempt, HttpOutcome},
    present, require, CheckError, Checked,
};

pub(super) fn subject<'a>(sample: &'a Sample, id: &str) -> Checked<&'a Subject> {
    present(
        sample
            .subjects
            .iter()
            .find(|item| item.subject_ref.as_str() == id),
        "missing_workload_subject",
    )
}

pub(super) fn observation<'a>(
    sample: &'a Sample,
    subject: &Subject,
) -> Checked<&'a SubjectObservation> {
    present(
        sample
            .subject_observations
            .iter()
            .find(|row| row.subject_ref == subject.subject_ref),
        "missing_workload_subject_observation",
    )
}

pub(super) fn reconciliation<'a>(
    result: &'a OperationResult,
    subject: &Subject,
    domain: Domain,
    stage: Stage,
) -> Checked<&'a Reconcile> {
    let record = present(
        result.reconciliation.iter().find(|row| {
            row.subject_ref == subject.subject_ref && row.authority == domain && row.stage == stage
        }),
        "missing_workload_authority_record",
    )?;
    if record.coverage != Coverage::Complete || record.status != ReconcileStatus::Observed {
        return Err(CheckError::Blocked("incomplete_workload_authority_record"));
    }
    Ok(record)
}

pub(super) fn fact<'a>(
    facts: &'a BTreeMap<String, Fact>,
    key: &str,
    sources: &[Source],
) -> Checked<&'a Fact> {
    let fact = present(facts.get(key), "missing_workload_source_fact")?;
    require(
        sources.contains(&fact.witness.source) && fact.witness.artifact.locator.is_some(),
        "workload_fact_source",
    )?;
    Ok(fact)
}

pub(super) fn event<'a>(
    events: &'a BTreeMap<String, Event>,
    key: &str,
    sources: &[Source],
) -> Checked<&'a Event> {
    let event = present(events.get(key), "missing_workload_source_event")?;
    require(
        sources.contains(&event.witness.source) && event.witness.artifact.locator.is_some(),
        "workload_event_source",
    )?;
    Ok(event)
}

pub(super) fn id(fact: &Fact) -> Checked<&str> {
    match &fact.value {
        FactValue::Id(id) => Ok(id.as_str()),
        _ => Err(CheckError::Failed("workload_id_fact_type")),
    }
}

pub(super) fn boolean(fact: &Fact) -> Checked<bool> {
    match fact.value {
        FactValue::Bool(value) => Ok(value),
        _ => Err(CheckError::Failed("workload_boolean_fact_type")),
    }
}

pub(super) fn count(fact: &Fact) -> Checked<u64> {
    match fact.value {
        FactValue::Int(value) => {
            u64::try_from(value.get()).map_err(|_| CheckError::Failed("negative_workload_count"))
        }
        _ => Err(CheckError::Failed("workload_count_fact_type")),
    }
}

pub(super) fn ids(fact: &Fact) -> Checked<BTreeSet<&str>> {
    match &fact.value {
        FactValue::Array(items) => {
            let mut ids = BTreeSet::new();
            for item in items {
                let FactItem::Id(id) = item else {
                    return Err(CheckError::Failed("workload_id_set_fact_type"));
                };
                require(ids.insert(id.as_str()), "duplicate_workload_id_fact")?;
            }
            Ok(ids)
        }
        _ => Err(CheckError::Failed("workload_id_set_fact_type")),
    }
}

pub(super) fn numbers(fact: &Fact) -> Checked<Vec<u64>> {
    let FactValue::Array(items) = &fact.value else {
        return Err(CheckError::Failed("workload_number_list_fact_type"));
    };
    items
        .iter()
        .map(|item| match item {
            FactItem::Int(value) => u64::try_from(value.get())
                .map_err(|_| CheckError::Failed("negative_workload_count")),
            _ => Err(CheckError::Failed("workload_number_list_fact_type")),
        })
        .collect()
}

pub(super) fn completed_attempts(sample: &Sample) -> Checked<BTreeMap<&str, &Attempt>> {
    let planned = ids(fact(
        &sample.facts,
        "planned_attempt_ids",
        &[Source::Operator],
    )?)?;
    let mut observed = BTreeMap::new();
    for attempt in &sample.attempts {
        let id = attempt.attempt_id.as_str();
        require(
            planned.contains(id) && observed.insert(id, attempt).is_none(),
            "workload_attempt_inventory_disagreement",
        )?;
        require(
            attempt.witness.source == Source::Runner && attempt.witness.artifact.locator.is_some(),
            "workload_attempt_source",
        )?;
    }
    if planned.is_empty() || observed.len() != planned.len() {
        return Err(CheckError::Blocked("missing_planned_workload_attempt"));
    }
    Ok(observed)
}

pub(super) fn http(attempt: &Attempt) -> Checked<HttpAttempt> {
    let outcome = match attempt.outcome {
        AttemptOutcome::Response => {
            HttpOutcome::Response(present(attempt.http_status, "missing_public_http_status")?)
        }
        AttemptOutcome::TransportError | AttemptOutcome::Timeout | AttemptOutcome::Cancelled => {
            HttpOutcome::UnexpectedTransportFailure
        }
        AttemptOutcome::Unknown => return Err(CheckError::Blocked("unknown_public_http_outcome")),
    };
    Ok(HttpAttempt { outcome })
}

/// When independent clocks overlap the boundary, membership is unresolved.
pub(super) fn in_window(start: &Stamp, end: &Stamp, at: &Stamp, clocks: &[Clock]) -> Checked<()> {
    elapsed_between(start, at, clocks)?;
    elapsed_between(at, end, clocks)?;
    Ok(())
}
