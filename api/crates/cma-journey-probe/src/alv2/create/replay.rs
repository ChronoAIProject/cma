//! Common operation replay conformance over the creation evidence groups.

use super::identity::{admission, observation, witnessed};
use super::settlement::{primary_id, record};
use super::CreationVariant;
use crate::alv2::{
    evidence::verify_artifact,
    idempotency::{
        check_operation_replay, Admission, Comparison, EvidenceRef, Issue, OperationIdentity,
        OperationReplay, Reconciliation, ReplayEffects, ReplayExpectation, Source as ReplaySource,
        TerminalReceipt, Witness as ReplayWitness,
    },
    reconcile::scope_complete,
    types::{
        Check, CheckOperator, Domain, FactItem, FactValue, Id, OperationResult, Source, Stage,
        Verdict, Witness,
    },
};
use std::path::Path;

type Projection<T> = Result<T, Issue>;

fn missing(key: &'static str) -> Issue {
    Issue::Missing(key)
}

fn fact_id(fact: &FactValue) -> Projection<&str> {
    match fact {
        FactValue::Id(value) => Ok(value.as_str()),
        _ => Err(Issue::Contradiction("creation_replay_identifier")),
    }
}

fn reference<'a>(
    root: &Path,
    result: &'a OperationResult,
    witness: &'a Witness,
    source: ReplaySource,
) -> Projection<EvidenceRef<'a>> {
    let required = match source {
        ReplaySource::Client | ReplaySource::PublicReceipt => Source::Runner,
        ReplaySource::Mongo => Source::MongoMajority,
        ReplaySource::Runtime => Source::Runtime,
        ReplaySource::Operator => Source::K8sOperator,
        ReplaySource::NyxId => Source::NyxidAudit,
        ReplaySource::Gateway => Source::CmaegAudit,
    };
    if witness.source != required {
        return Err(Issue::Contradiction("creation_replay_source"));
    }
    verify_artifact(root, &witness.artifact).map_err(|_| missing("creation_replay_artifact"))?;
    Ok(EvidenceRef {
        source,
        source_ref: witness.source_ref.as_str(),
        artifact: witness.artifact.sha256.as_str(),
        locator: witness.artifact.locator.as_ref().map_or("", Id::as_str),
        scope: result.sample.sample_id.as_str(),
    })
}

struct PreparedReplay<'a> {
    original: ReplayWitness<'a, Admission<'a>>,
    retries: Vec<ReplayWitness<'a, Admission<'a>>>,
    settled: ReplayWitness<'a, TerminalReceipt<'a>>,
    terminal_replays: Vec<ReplayWitness<'a, TerminalReceipt<'a>>>,
    effect_evidence: EvidenceRef<'a>,
    effect_operation: &'a str,
    effect_ids: Vec<&'a str>,
    unauthorized_changed: bool,
    reconciliation: Reconciliation<'a>,
}

impl<'a> PreparedReplay<'a> {
    fn trial(&'a self) -> OperationReplay<'a> {
        OperationReplay {
            original: ReplayWitness {
                evidence: self.original.evidence,
                value: self.original.value.clone(),
            },
            retries: &self.retries,
            settled: ReplayWitness {
                evidence: self.settled.evidence,
                value: self.settled.value,
            },
            terminal_replays: &self.terminal_replays,
            effects: ReplayWitness {
                evidence: self.effect_evidence,
                value: ReplayEffects {
                    operation: self.effect_operation,
                    effect_ids: &self.effect_ids,
                    unauthorized_state_changed: self.unauthorized_changed,
                },
            },
            reconciliation: &self.reconciliation,
            successor: None,
            stale_authority: None,
            followup: None,
        }
    }
}

fn prepare_replay<'a>(root: &Path, result: &'a OperationResult) -> Projection<PreparedReplay<'a>> {
    let subject = primary_id(result).ok_or(missing("creation_replay_subject"))?;
    let observed = observation(result, subject).ok_or(missing("creation_replay_observation"))?;
    let admitted = observed
        .events
        .get("durable_admitted")
        .ok_or(missing("creation_replay_admission"))?;
    let first = result
        .sample
        .attempts
        .first()
        .ok_or(missing("creation_replay_attempts"))?;
    if admission(result, first, observed) != Some(true) {
        return Err(Issue::Contradiction("creation_replay_original_admission"));
    }
    let coverage = scope_complete(&result.sample, &result.reconciliation, &[]);
    if coverage.verdict != Verdict::Pass {
        return Err(missing("creation_replay_authorities"));
    }
    let admission_value = |key| {
        fact_id(
            witnessed(&observed.facts, key, admitted)
                .ok_or(missing("creation_replay_admission_fact"))?,
        )
    };
    let deadline = |value: &str| {
        value
            .parse::<u64>()
            .map_err(|_| Issue::Contradiction("creation_replay_deadline"))
    };
    let original = ReplayWitness {
        evidence: reference(root, result, &admitted.witness, ReplaySource::Mongo)?,
        value: Admission {
            request: OperationIdentity::Public {
                key: admission_value("admitted_logical_key_sha256")?,
                request_sha256: admission_value("admitted_request_sha256")?,
            },
            operation: admission_value("admitted_operation_ref")?,
            receipt: admission_value("admission_receipt_sha256")?,
            deadline_ns: Some(deadline(admission_value("original_deadline_ns")?)?),
        },
    };
    let mut retries = Vec::new();
    let mut terminal_replays = Vec::new();
    for (index, attempt) in result.sample.attempts.iter().enumerate().skip(1) {
        if attempt.subject_ref != *subject
            || attempt.ordinal.get() != (index + 1) as u64
            || !attempt
                .http_status
                .is_some_and(|status| (200..300).contains(&status))
        {
            return Err(Issue::Contradiction("creation_replay_attempt_scope"));
        }
        let retry_value = |suffix: &str| -> Projection<&str> {
            let key = format!("replay_{}_{suffix}", attempt.ordinal.get());
            let fact = observed
                .facts
                .get(&key)
                .ok_or(missing("creation_replay_retry_fact"))?;
            if fact.witness != attempt.witness {
                return Err(Issue::Contradiction("creation_replay_retry_witness"));
            }
            fact_id(&fact.value)
        };
        let evidence = reference(root, result, &attempt.witness, ReplaySource::PublicReceipt)?;
        let operation = retry_value("operation_ref")?;
        let receipt = retry_value("receipt_ref")?;
        retries.push(ReplayWitness {
            evidence,
            value: Admission {
                request: OperationIdentity::Public {
                    key: attempt
                        .logical_key_sha256
                        .as_ref()
                        .ok_or(missing("creation_replay_key"))?
                        .as_str(),
                    request_sha256: attempt
                        .request_sha256
                        .as_ref()
                        .ok_or(missing("creation_replay_request"))?
                        .as_str(),
                },
                operation,
                receipt,
                deadline_ns: Some(deadline(retry_value("deadline_ns")?)?),
            },
        });
        terminal_replays.push(ReplayWitness {
            evidence,
            value: TerminalReceipt {
                operation,
                receipt,
                resource: retry_value("resource_ref")?,
                state: retry_value("state")?,
                status: attempt
                    .http_status
                    .ok_or(missing("creation_replay_status"))?,
                body_sha256: attempt
                    .receipt_sha256
                    .as_ref()
                    .ok_or(missing("creation_replay_receipt"))?
                    .as_str(),
            },
        });
    }

    let mongo = record(result, subject, Domain::M, Stage::Terminal)
        .ok_or(missing("creation_replay_terminal"))?;
    let terminal_value = |key| -> Projection<&str> {
        let fact = mongo
            .facts
            .get(key)
            .ok_or(missing("creation_replay_terminal_fact"))?;
        if fact.witness != mongo.witness {
            return Err(Issue::Contradiction("creation_replay_terminal_witness"));
        }
        fact_id(&fact.value)
    };
    let status = terminal_value("terminal_http_status")?
        .parse::<u16>()
        .map_err(|_| Issue::Contradiction("creation_replay_terminal_status"))?;
    let settled = ReplayWitness {
        evidence: reference(root, result, &mongo.witness, ReplaySource::Mongo)?,
        value: TerminalReceipt {
            operation: terminal_value("terminal_operation_ref")?,
            receipt: terminal_value("terminal_receipt_ref")?,
            resource: terminal_value("terminal_resource_ref")?,
            state: terminal_value("terminal_creation_state")?,
            status,
            body_sha256: terminal_value("terminal_receipt_sha256")?,
        },
    };
    let primary = result
        .sample
        .subjects
        .iter()
        .find(|item| &item.subject_ref == subject)
        .ok_or(missing("creation_replay_subject"))?;
    if settled.value.resource != primary.resource_ref.as_str() {
        return Err(Issue::Contradiction("creation_replay_terminal_resource"));
    }

    let runtime = record(result, subject, Domain::R, Stage::Settled)
        .ok_or(missing("creation_replay_effects"))?;
    let effect_fact = |key| -> Projection<&FactValue> {
        let fact = runtime
            .facts
            .get(key)
            .ok_or(missing("creation_replay_effect_fact"))?;
        if fact.witness != runtime.witness {
            return Err(Issue::Contradiction("creation_replay_effect_witness"));
        }
        Ok(&fact.value)
    };
    let FactValue::Array(items) = effect_fact("applied_creation_effect_ids")? else {
        return Err(Issue::Contradiction("creation_replay_effect_ids"));
    };
    let effect_ids = items
        .iter()
        .map(|item| match item {
            FactItem::Id(value) => Ok(value.as_str()),
            _ => Err(Issue::Contradiction("creation_replay_effect_id")),
        })
        .collect::<Projection<Vec<_>>>()?;
    let FactValue::Bool(unauthorized_changed) = effect_fact("unauthorized_state_changed")? else {
        return Err(Issue::Contradiction("creation_replay_unauthorized_state"));
    };

    let comparison = |domain, source| -> Projection<Comparison<'a>> {
        let before = record(result, subject, domain, Stage::Before)
            .ok_or(missing("creation_replay_before"))?;
        let settled = record(result, subject, domain, Stage::Settled)
            .ok_or(missing("creation_replay_settled"))?;
        Ok(Comparison {
            before: reference(root, result, &before.witness, source)?,
            settled: reference(root, result, &settled.witness, source)?,
        })
    };
    Ok(PreparedReplay {
        original,
        retries,
        settled,
        terminal_replays,
        effect_evidence: reference(root, result, &runtime.witness, ReplaySource::Runtime)?,
        effect_operation: fact_id(effect_fact("creation_effect_operation_ref")?)?,
        effect_ids,
        unauthorized_changed: *unauthorized_changed,
        reconciliation: Reconciliation {
            mongo: comparison(Domain::M, ReplaySource::Mongo)?,
            runtime: comparison(Domain::R, ReplaySource::Runtime)?,
            kubernetes: comparison(Domain::K, ReplaySource::Operator)?,
            nyxid: comparison(Domain::N, ReplaySource::NyxId)?,
            gateway: comparison(Domain::G, ReplaySource::Gateway)?,
        },
    })
}

fn verify_group(root: &Path, results: &[&OperationResult], variant: CreationVariant) -> Verdict {
    let prepared = results
        .iter()
        .map(|result| prepare_replay(root, result))
        .collect::<Projection<Vec<_>>>();
    let result = prepared.and_then(|prepared| {
        let trials: Vec<_> = prepared.iter().map(PreparedReplay::trial).collect();
        check_operation_replay(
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
    });
    match result {
        Ok(_) => Verdict::Pass,
        Err(Issue::Missing(_)) => Verdict::Blocked,
        Err(Issue::Contradiction(_)) => Verdict::Fail,
    }
}

/// Recompute both creation replay populations from the original scoped source
/// records in the authenticated bundle. The individual sample flags do not
/// establish group conformance.
pub fn validate_creation_replays(root: &Path, results: &[OperationResult]) -> Vec<Check> {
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
        let verdict = verify_group(root, &group, variant);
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
