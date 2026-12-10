//! Resolve the conformance projection against witnesses in the immutable case.
use super::{
    check, EvidenceRef, Issue, OperationReplay, ReceiptPhase, Source, TrialContext, Verdict,
};
use crate::alv2::{
    evidence::{artifact_path, decode, digest},
    types::{
        Artifact, CaseClass, Execution, FactValue, OperationResult, Source as SchemaSource,
        Witness as SchemaWitness,
    },
};
use cma_qualification::lease_contract;
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

const MAX_PROJECTION_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const PROJECTION_LOCATOR: &str = "u7_conformance";
pub(crate) const REPLAY_PROJECTION_LOCATOR: &str = "u7_operation_replay";

/// Load the operator's digest-pinned normalization of the raw observations.
pub(crate) fn read_projection(bundle: &Path, result: &OperationResult) -> Verdict<Vec<u8>> {
    read_projection_at(bundle, result, PROJECTION_LOCATOR)
}

pub(crate) fn read_replay_projection(bundle: &Path, result: &OperationResult) -> Verdict<Vec<u8>> {
    read_projection_at(bundle, result, REPLAY_PROJECTION_LOCATOR)
}

fn declared_projection<'a>(result: &'a OperationResult, locator: &str) -> Verdict<&'a Artifact> {
    let mut matches = result.sample.raw_refs.iter().filter(|artifact| {
        artifact
            .locator
            .as_ref()
            .is_some_and(|id| id.as_str() == locator)
    });
    let Some(artifact) = matches.next() else {
        return Err(Issue::Missing("conformance_projection"));
    };
    if matches.next().is_some() {
        return Err(Issue::Contradiction("ambiguous_conformance_projection"));
    }
    Ok(artifact)
}

fn read_projection_at(bundle: &Path, result: &OperationResult, locator: &str) -> Verdict<Vec<u8>> {
    let artifact = declared_projection(result, locator)?;
    let path = artifact_path(bundle, artifact)
        .map_err(|_| Issue::Contradiction("conformance_projection_path"))?;
    let bytes = crate::config::bounded_read(&path, MAX_PROJECTION_BYTES)
        .map_err(|_| Issue::Missing("conformance_projection_bytes"))?;
    if digest(&bytes) != artifact.sha256 {
        return Err(Issue::Contradiction("conformance_projection_digest"));
    }
    Ok(bytes)
}

/// Convert only an artifact that is declared in the authenticated case. Every
/// nested witness must resolve to an actual evidence record in that case.
pub(crate) fn project_trial<'a>(
    result: &OperationResult,
    bytes: &'a [u8],
) -> Verdict<TrialContext<'a>> {
    let value = authenticated_projection(result, bytes, PROJECTION_LOCATOR)?;
    let projection = serde_json::from_slice::<TrialContext<'a>>(bytes)
        .map_err(|_| Issue::Contradiction("conformance_projection_shape"))?;
    check(
        projection.scope == result.sample.sample_id.as_str(),
        "projection_sample_scope",
    )?;
    verify_case_references(result, &value)?;
    Ok(projection)
}

/// Decode one independently recorded replay trial for the frozen operation
/// group. The ordered receipt witnesses must cover the complete case history.
pub(crate) fn project_operation_replay<'a>(
    result: &OperationResult,
    bytes: &'a [u8],
) -> Verdict<OperationReplay<'a>> {
    let value = authenticated_projection(result, bytes, REPLAY_PROJECTION_LOCATOR)?;
    let replay = serde_json::from_slice::<OperationReplay<'a>>(bytes)
        .map_err(|_| Issue::Contradiction("operation_replay_projection_shape"))?;
    let sample = &result.sample;
    check(
        sample.class == CaseClass::Conformance
            && sample.execution == Execution::Completed
            && sample.variant.as_str().starts_with("operation_replay_")
            && replay.case_id == sample.case_id.as_str()
            && replay.original.evidence.scope == sample.sample_id.as_str(),
        "operation_replay_sample",
    )?;
    verify_case_references(result, &value)?;
    verify_history_facts(result, &replay, "receipt")?;
    if sample
        .variant
        .as_str()
        .strip_prefix("operation_replay_")
        .is_some_and(super::replay::offline_deletion)
    {
        verify_offline_deletion(result, &replay)?;
    }
    if let Some(followup) = &replay.followup {
        verify_history_facts(result, &followup.replay, "followup_receipt")?;
    }
    Ok(replay)
}

fn verify_offline_deletion(result: &OperationResult, replay: &OperationReplay<'_>) -> Verdict<()> {
    let facts = &result.sample.facts;
    let tombstone = facts
        .get("offline_tombstone_effect")
        .ok_or(Issue::Missing("offline_tombstone_effect"))?;
    let value = serde_json::to_value(&tombstone.value)
        .map_err(|_| Issue::Contradiction("offline_tombstone_effect"))?;
    let [effect_id] = replay.effects.value.effect_ids.as_slice() else {
        return Err(Issue::Contradiction("offline_tombstone_effect"));
    };
    check(
        matches_reference(replay.effects.evidence, &tombstone.witness)
            && value
                == serde_json::json!([
                    replay.settled.value.resource,
                    replay.effects.value.operation,
                    effect_id,
                ]),
        "offline_tombstone_effect",
    )?;
    for (key, expected) in [
        (
            "offline_runtime_rpc_count",
            replay.reconciliation.runtime.settled,
        ),
        ("offline_revive_count", replay.reconciliation.mongo.settled),
    ] {
        let fact = facts.get(key).ok_or(Issue::Missing(key))?;
        check(
            matches_reference(expected, &fact.witness)
                && matches!(fact.value, FactValue::Int(count) if count.get() == 0),
            key,
        )?;
    }
    Ok(())
}

fn authenticated_projection(
    result: &OperationResult,
    bytes: &[u8],
    locator: &str,
) -> Verdict<Value> {
    if bytes.len() > MAX_PROJECTION_BYTES {
        return Err(Issue::Contradiction("conformance_projection_size"));
    }
    check(
        declared_projection(result, locator)?.sha256 == digest(bytes),
        "conformance_projection_digest",
    )?;
    decode::<Value>(bytes).map_err(|_| Issue::Contradiction("conformance_projection_json"))
}

fn verify_case_references(result: &OperationResult, value: &Value) -> Verdict<()> {
    let canonical = serde_json::to_value((&result.sample, &result.faults, &result.reconciliation))
        .map_err(|_| Issue::Contradiction("case_witness_encoding"))?;
    let mut witnesses = Vec::new();
    collect_witnesses(&canonical, &mut witnesses);
    verify_references(value, result.sample.sample_id.as_str(), &witnesses)
}

fn verify_history_facts(
    result: &OperationResult,
    replay: &OperationReplay<'_>,
    field: &str,
) -> Verdict<()> {
    let facts = &result.sample.facts;
    let admission = &replay.original;
    let kind = facts
        .get(&format!("{field}_admission"))
        .ok_or(Issue::Missing("receipt_admission_fact"))?;
    let value = serde_json::to_value(&kind.value)
        .map_err(|_| Issue::Contradiction("receipt_admission_fact"))?;
    check(
        matches_reference(admission.evidence, &kind.witness)
            && value
                == serde_json::json!([
                    admission.value.kind,
                    admission.value.operation,
                    admission.value.receipt
                ]),
        "receipt_admission_fact",
    )?;
    let prefix = format!("{field}_transition_");
    check(
        facts.keys().filter(|key| key.starts_with(&prefix)).count() == replay.history.len(),
        "receipt_history_coverage",
    )?;
    for witness in &replay.history {
        let transition = &witness.value;
        let fact = facts
            .get(&format!("{prefix}{}", transition.position))
            .ok_or(Issue::Missing("receipt_history_fact"))?;
        let mut expected = vec![transition.operation, transition.receipt];
        let status;
        match transition.phase {
            ReceiptPhase::Admitted => expected.push("admitted"),
            ReceiptPhase::Executing => expected.push(lease_contract::EXECUTING_PHASE),
            ReceiptPhase::FencingRollback => expected.push(lease_contract::FENCING_ROLLBACK_PHASE),
            ReceiptPhase::Superseded { by } => expected.extend(["superseded", by]),
            ReceiptPhase::Terminal(receipt) => {
                status = receipt.status.to_string();
                expected.extend([
                    "terminal",
                    receipt.resource,
                    receipt.state,
                    &status,
                    receipt.body_sha256,
                ]);
            }
        }
        let value = serde_json::to_value(&fact.value)
            .map_err(|_| Issue::Contradiction("receipt_history_fact"))?;
        check(
            matches_reference(witness.evidence, &fact.witness)
                && value == serde_json::json!(expected),
            "receipt_history_fact",
        )?;
    }
    Ok(())
}

fn collect_witnesses(value: &Value, witnesses: &mut Vec<SchemaWitness>) {
    match value {
        Value::Object(fields) => {
            if fields.contains_key("source_ref") && fields.contains_key("artifact") {
                if let Ok(witness) = SchemaWitness::deserialize(value) {
                    witnesses.push(witness);
                    return;
                }
            }
            for child in fields.values() {
                collect_witnesses(child, witnesses);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_witnesses(child, witnesses);
            }
        }
        _ => {}
    }
}

fn verify_references(value: &Value, scope: &str, witnesses: &[SchemaWitness]) -> Verdict<()> {
    match value {
        Value::Object(fields) if fields.contains_key("ticks_ns") => {
            let reference = fields
                .get("witness")
                .ok_or(Issue::Missing("projection_clock_witness"))?;
            let clock = fields
                .get("clock_id")
                .and_then(Value::as_str)
                .ok_or(Issue::Contradiction("projection_clock_id"))?;
            let nanos = fields
                .get("ticks_ns")
                .and_then(Value::as_u64)
                .ok_or(Issue::Contradiction("projection_clock_ticks"))?;
            let reference = parse_reference(reference, scope)?;
            if !witnesses.iter().any(|witness| {
                matches_reference(reference, witness)
                    && witness.at.clock_id.as_str() == clock
                    && witness
                        .at
                        .mono_ns
                        .is_some_and(|stamp| stamp.get() == u128::from(nanos))
            }) {
                return Err(Issue::Contradiction("projection_clock_witness"));
            }
        }
        Value::Object(fields)
            if fields.contains_key("artifact") && fields.contains_key("source") =>
        {
            let reference = parse_reference(value, scope)?;
            if !witnesses
                .iter()
                .any(|witness| matches_reference(reference, witness))
            {
                return Err(Issue::Contradiction("projection_witness_binding"));
            }
        }
        Value::Object(fields) => {
            for child in fields.values() {
                verify_references(child, scope, witnesses)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                verify_references(child, scope, witnesses)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn parse_reference<'a>(value: &'a Value, scope: &str) -> Verdict<EvidenceRef<'a>> {
    let reference = EvidenceRef::deserialize(value)
        .map_err(|_| Issue::Contradiction("projection_witness_shape"))?;
    if reference.scope != scope {
        return Err(Issue::Contradiction("projection_witness_scope"));
    }
    Ok(reference)
}

pub(super) fn matches_reference(reference: EvidenceRef<'_>, witness: &SchemaWitness) -> bool {
    let source_matches = match reference.source {
        Source::Client | Source::PublicReceipt => witness.source == SchemaSource::Runner,
        Source::Mongo => witness.source == SchemaSource::MongoMajority,
        Source::Runtime => witness.source == SchemaSource::Runtime,
        Source::Operator => matches!(
            witness.source,
            SchemaSource::Operator | SchemaSource::K8sOperator
        ),
        Source::NyxId => witness.source == SchemaSource::NyxidAudit,
        Source::Gateway => witness.source == SchemaSource::CmaegAudit,
    };
    source_matches
        && reference.source_ref == witness.source_ref.as_str()
        && matches_artifact(reference, &witness.artifact)
}

fn matches_artifact(reference: EvidenceRef<'_>, artifact: &Artifact) -> bool {
    reference.artifact == artifact.sha256.as_str()
        && reference.locator == artifact.locator.as_ref().map_or("", |id| id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alv2::types::{Id, Ns, Sha, Stamp, Utc};
    use serde_json::json;

    #[test]
    fn projection_ticks_must_match_the_same_authenticated_incarnation() {
        let sha = "a".repeat(64);
        let record = SchemaWitness {
            source: SchemaSource::Runtime,
            source_ref: Id::new("runtime-1").unwrap(),
            at: Stamp {
                clock_id: Id::new("runtime-clock").unwrap(),
                utc: Utc::new("2026-01-01T00:00:00Z").unwrap(),
                mono_ns: Some(Ns::new(15_000_000).unwrap()),
                uncertainty_ns: Ns::new(0).unwrap(),
            },
            artifact: Artifact {
                path: "runtime.jsonl".into(),
                sha256: Sha::new(sha.clone()).unwrap(),
                locator: Some(Id::new("record-1").unwrap()),
            },
        };
        let mut projected = json!({
            "witness": {
                "source": "runtime", "source_ref": "runtime-1", "artifact": sha,
                "locator": "record-1", "scope": "sample-1",
            },
            "clock_id": "runtime-clock", "ticks_ns": 15_000_000_u64,
        });
        let records = [record];
        assert_eq!(verify_references(&projected, "sample-1", &records), Ok(()));
        projected["ticks_ns"] = json!(15_000_001_u64);
        assert_eq!(
            verify_references(&projected, "sample-1", &records),
            Err(Issue::Contradiction("projection_clock_witness"))
        );
        projected["ticks_ns"] = json!(15_000_000_u64);
        projected["witness"]["source_ref"] = json!("replacement-runtime");
        assert_eq!(
            verify_references(&projected, "sample-1", &records),
            Err(Issue::Contradiction("projection_clock_witness"))
        );
    }
}
