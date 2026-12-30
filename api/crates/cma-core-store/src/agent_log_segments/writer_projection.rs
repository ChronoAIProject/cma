//! Pure, bounded publication delta. Coalesce evidence keys after sequential
//! folding so repeated changes in one batch never issue competing upserts.
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogProjectionState,
};
use mongodb::bson::{self, Document};
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::writer_plan::{ensure_append_batch_size, SourceFormat};
use super::{corrupt, digest, evidence, Head};

pub mod custody;
pub mod limits;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Projection {
    #[serde(rename = "_id")]
    pub agent_id: String,
    pub format_version: i64,
    pub incarnation: String,
    pub evidence_generation: String,
    pub through_seq: i64,
    pub head_revision: i64,
    pub record: AgentLogProjectionState,
}

pub struct ProjectionDelta {
    pub expected_revision: i64,
    pub expected_through: i64,
    pub projection: Document,
    pub evidence: Vec<Document>,
}

// formal: open — Fold the exact publication projection delta. | Custody, sequence and BSON budgets use verified rules. The evidence map still needs a rule for its selected values and order.
pub fn plan(
    current: &Agent,
    next: &Agent,
    before: &Head,
    after: &Head,
    state: &AgentLogProjectionState,
    logs: &[AgentLogEntry],
    source: SourceFormat,
) -> Result<ProjectionDelta, SandboxStoreError> {
    ensure_append_batch_size(logs.len())?;
    before.validate()?;
    after.validate()?;
    if !custody::starts(
        source,
        before.active_ordinal,
        (before.revision, after.revision),
        (
            before.agent_id.as_str(),
            current.id.as_str(),
            next.id.as_str(),
        ),
    ) {
        return Err(corrupt());
    }
    if !custody::progresses(
        custody::ProjectionHead {
            agent: before.agent_id.as_str(),
            incarnation: before.incarnation.as_str(),
            evidence_generation: before.evidence_generation.as_str(),
            last_seq: before.last_seq,
        },
        custody::ProjectionHead {
            agent: after.agent_id.as_str(),
            incarnation: after.incarnation.as_str(),
            evidence_generation: after.evidence_generation.as_str(),
            last_seq: after.last_seq,
        },
        &digest::incarnation(current),
        (current.conversation.last_seq, next.conversation.last_seq),
        logs.len(),
    ) {
        return Err(corrupt());
    }
    let (state, changes) = state
        .plan_publication(current, next, logs)
        .map_err(SandboxStoreError::Corrupt)?;
    let mut evidence_rows = BTreeMap::new();
    for change in changes {
        let row = evidence::plan(after, change)?;
        let key = row.get_str("_id").map_err(|_| corrupt())?.to_owned();
        evidence_rows.insert(key, row);
    }
    for row in evidence_rows.values() {
        evidence::read_evidence(
            after,
            row.get_str("kind").map_err(|_| corrupt())?,
            row.get_str("entity_key").map_err(|_| corrupt())?,
            row.clone(),
        )?;
    }
    let projection = bson::serialize_to_document(&Projection {
        agent_id: after.agent_id.clone(),
        format_version: after.projection_format,
        incarnation: after.incarnation.clone(),
        evidence_generation: after.evidence_generation.clone(),
        through_seq: after.last_seq,
        head_revision: after.revision,
        record: state,
    })
    .map_err(|_| corrupt())?;
    if !limits::bytes_allowed(
        bson::serialize_to_vec(&projection)
            .ok()
            .map(|bytes| bytes.len()),
    ) || !limits::evidence_rows_allowed(evidence_rows.len())
        || evidence_rows.values().any(|row| {
            !limits::bytes_allowed(bson::serialize_to_vec(row).ok().map(|bytes| bytes.len()))
        })
    {
        return Err(corrupt());
    }
    Ok(ProjectionDelta {
        expected_revision: before.revision,
        expected_through: before.last_seq,
        projection,
        evidence: evidence_rows.into_values().collect(),
    })
}
