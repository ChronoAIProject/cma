//! Resolve the conformance projection against witnesses in the immutable case.
use super::{EvidenceRef, Issue, Source, TrialContext, Verdict};
use crate::alv2::{
    evidence::{artifact_path, decode, digest},
    types::{Artifact, OperationResult, Source as SchemaSource, Witness as SchemaWitness},
};
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

const MAX_PROJECTION_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const PROJECTION_LOCATOR: &str = "u7_conformance";

/// Load the operator's digest-pinned normalization of the raw observations.
pub(crate) fn read_projection(bundle: &Path, result: &OperationResult) -> Verdict<Vec<u8>> {
    let mut matches = result.sample.raw_refs.iter().filter(|artifact| {
        artifact
            .locator
            .as_ref()
            .is_some_and(|id| id.as_str() == PROJECTION_LOCATOR)
    });
    let Some(artifact) = matches.next() else {
        return Err(Issue::Missing("conformance_projection"));
    };
    if matches.next().is_some() {
        return Err(Issue::Contradiction("ambiguous_conformance_projection"));
    }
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
    if bytes.len() > MAX_PROJECTION_BYTES {
        return Err(Issue::Contradiction("conformance_projection_size"));
    }
    let sha = digest(bytes);
    if !result.sample.raw_refs.iter().any(|artifact| {
        artifact.sha256 == sha
            && artifact
                .locator
                .as_ref()
                .is_some_and(|id| id.as_str() == PROJECTION_LOCATOR)
    }) {
        return Err(Issue::Contradiction("undeclared_conformance_projection"));
    }
    let value =
        decode::<Value>(bytes).map_err(|_| Issue::Contradiction("conformance_projection_json"))?;
    let projection = serde_json::from_slice::<TrialContext<'a>>(bytes)
        .map_err(|_| Issue::Contradiction("conformance_projection_shape"))?;
    if projection.scope != result.sample.sample_id.as_str() {
        return Err(Issue::Contradiction("projection_sample_scope"));
    }
    let canonical = serde_json::to_value((&result.sample, &result.faults, &result.reconciliation))
        .map_err(|_| Issue::Contradiction("case_witness_encoding"))?;
    let mut witnesses = Vec::new();
    collect_witnesses(&canonical, &mut witnesses);
    verify_references(&value, projection.scope, &witnesses)?;
    Ok(projection)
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

fn matches_reference(reference: EvidenceRef<'_>, witness: &SchemaWitness) -> bool {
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
