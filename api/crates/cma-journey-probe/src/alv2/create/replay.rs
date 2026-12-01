//! Common operation replay conformance over the creation evidence groups.

use super::identity::{admission, observation, witnessed};
use super::settlement::{primary_id, record};
use super::CreationVariant;
use crate::alv2::{
    idempotency::{
        check_operation_replay, project_operation_replay, read_replay_projection, EvidenceRef,
        Issue, OperationIdentity, ReplayExpectation,
    },
    reconcile::scope_complete,
    types::{
        Check, CheckOperator, Domain, FactValue, Id, OperationResult, PlanCase, Stage, Verdict,
        Witness,
    },
};
use std::path::Path;

fn binds(reference: EvidenceRef<'_>, witness: &Witness) -> bool {
    reference.source_ref == witness.source_ref.as_str()
        && reference.artifact == witness.artifact.sha256.as_str()
        && reference.locator == witness.artifact.locator.as_ref().map_or("", Id::as_str)
}

fn verify_group(
    root: &Path,
    planned_cases: &[PlanCase],
    results: &[&OperationResult],
    variant: CreationVariant,
) -> Verdict {
    let verification = (|| {
        let bytes = results
            .iter()
            .map(|result| read_replay_projection(root, result))
            .collect::<Result<Vec<_>, _>>()?;
        let mut trials = Vec::new();
        for (result, bytes) in results.iter().zip(&bytes) {
            let replay = project_operation_replay(result, bytes)?;
            let subject = primary_id(result).ok_or(Issue::Missing("creation_replay_subject"))?;
            let observed =
                observation(result, subject).ok_or(Issue::Missing("creation_replay_admission"))?;
            let first = result
                .sample
                .attempts
                .first()
                .ok_or(Issue::Missing("creation_replay_attempt"))?;
            let admitted = observed
                .events
                .get("durable_admitted")
                .ok_or(Issue::Missing("creation_replay_admission"))?;
            let Some(FactValue::Id(deadline)) =
                witnessed(&observed.facts, "original_deadline_ns", admitted)
            else {
                return Err(Issue::Missing("creation_replay_deadline"));
            };
            let deadline = deadline
                .as_str()
                .parse::<u64>()
                .map_err(|_| Issue::Contradiction("creation_replay_deadline"))?;
            let primary = result
                .sample
                .subjects
                .iter()
                .find(|item| &item.subject_ref == subject)
                .ok_or(Issue::Missing("creation_replay_subject"))?;
            if admission(result, first, observed) != Some(true)
                || replay.original.value.request
                    != (OperationIdentity::Public {
                        key: first
                            .logical_key_sha256
                            .as_ref()
                            .ok_or(Issue::Missing("creation_replay_key"))?
                            .as_str(),
                        request_sha256: first
                            .request_sha256
                            .as_ref()
                            .ok_or(Issue::Missing("creation_replay_request"))?
                            .as_str(),
                    })
                || Some(replay.original.value.operation)
                    != primary.operation_ref.as_ref().map(Id::as_str)
                || replay.original.value.deadline_ns != Some(deadline)
                || !binds(replay.original.evidence, &admitted.witness)
                || replay.settled.value.resource != primary.resource_ref.as_str()
                || replay.retries.len() + 1 != result.sample.attempts.len()
            {
                return Err(Issue::Contradiction("creation_replay_original_identity"));
            }
            if scope_complete(&result.sample, &result.reconciliation, &[]).verdict != Verdict::Pass
            {
                return Err(Issue::Missing("creation_replay_authorities"));
            }
            for (attempt, retry) in result.sample.attempts.iter().skip(1).zip(&replay.retries) {
                let key = attempt
                    .logical_key_sha256
                    .as_ref()
                    .ok_or(Issue::Missing("creation_replay_key"))?;
                let request = attempt
                    .request_sha256
                    .as_ref()
                    .ok_or(Issue::Missing("creation_replay_request"))?;
                if attempt.subject_ref != *subject
                    || !binds(retry.evidence, &attempt.witness)
                    || retry.value.request
                        != (OperationIdentity::Public {
                            key: key.as_str(),
                            request_sha256: request.as_str(),
                        })
                {
                    return Err(Issue::Contradiction("creation_replay_retry_identity"));
                }
            }
            for (domain, comparison) in [
                (Domain::M, &replay.reconciliation.mongo),
                (Domain::R, &replay.reconciliation.runtime),
                (Domain::K, &replay.reconciliation.kubernetes),
                (Domain::N, &replay.reconciliation.nyxid),
                (Domain::G, &replay.reconciliation.gateway),
            ] {
                for (stage, reference) in [
                    (Stage::Before, comparison.before),
                    (Stage::Settled, comparison.settled),
                ] {
                    let observed = record(result, subject, domain, stage)
                        .ok_or(Issue::Missing("creation_replay_authority"))?;
                    if !binds(reference, &observed.witness) {
                        return Err(Issue::Contradiction("creation_replay_authority_scope"));
                    }
                }
            }
            trials.push(replay);
        }
        check_operation_replay(
            planned_cases,
            &ReplayExpectation {
                suffix: if variant.warm() {
                    "warm_create"
                } else {
                    "cold_create"
                },
                durable_deadline: true,
                terminal_state: if variant.warm() { "Ready" } else { "Active" },
                superseded: false,
                effect_count: 1,
                needs_stale_authority: false,
                followup_terminal_state: None,
            },
            &trials,
        )
    })();
    match verification {
        Ok(_) => Verdict::Pass,
        Err(Issue::Missing(_)) => Verdict::Blocked,
        Err(Issue::Contradiction(_)) => Verdict::Fail,
    }
}

/// Recompute both creation replay populations using the common verifier and
/// the frozen case declarations from the authenticated manifest.
pub fn validate_creation_replays(
    root: &Path,
    planned_cases: &[PlanCase],
    results: &[OperationResult],
) -> Vec<Check> {
    [
        CreationVariant::ReplayWarmCreate,
        CreationVariant::ReplayColdCreate,
    ]
    .into_iter()
    .map(|variant| {
        let group: Vec<_> = results
            .iter()
            .filter(|result| result.sample.variant.as_str() == variant.label())
            .collect();
        let verdict = verify_group(root, planned_cases, &group, variant);
        let id = |value: &str| Id::new(value).expect("replay check identifier");
        Check {
            check_id: id(variant.label()),
            verdict,
            rule_ref: id("table8.1.create.replay"),
            operator: CheckOperator::Predicate,
            expected: Some(FactValue::Bool(true)),
            observed: match verdict {
                Verdict::Pass => Some(FactValue::Bool(true)),
                Verdict::Fail => Some(FactValue::Bool(false)),
                Verdict::Blocked => None,
            },
            unit: None,
            reason_code: id(match verdict {
                Verdict::Pass => "passed",
                Verdict::Fail => "replay_contradiction",
                Verdict::Blocked => "replay_evidence_missing",
            }),
            sample_ids: group
                .iter()
                .map(|result| result.sample.sample_id.clone())
                .collect(),
            evidence_refs: group
                .iter()
                .flat_map(|result| result.sample.raw_refs.iter().cloned())
                .collect(),
        }
    })
    .collect()
}
