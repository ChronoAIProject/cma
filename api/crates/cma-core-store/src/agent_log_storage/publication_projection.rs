//! Retained semantic projection and its captured Agent log binding.

use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::bson::{self, Document};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{
    agent_log_reader_rules::{retained_projection_matches, ProjectionBinding, SourceFormat},
    agent_log_segments::{corrupt, digest, Head},
};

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

impl Projection {
    /// Decode the original closed BSON shape.
    // formal: blocked — Decode the retained wire record. | BSON | agent_log_strand_c::projection_binding_rejects_foreign_generation_or_progress
    pub fn read(row: Document) -> Result<Self, SandboxStoreError> {
        bson::deserialize_from_document(row).map_err(|_| corrupt())
    }

    /// Verify the row against the captured head and its aggregate.
    // formal: blocked — Observe the stored row and validate the retained aggregate state. | BSON and Agent | segmented_transaction_capture_requires_projection_and_binds_original_points
    pub fn into_validated_state(
        self,
        agent: &Agent,
        head: &Head,
    ) -> Result<AgentLogProjectionState, SandboxStoreError> {
        let row = ProjectionBinding {
            agent_id: &self.agent_id,
            incarnation: &self.incarnation,
            evidence_generation: &self.evidence_generation,
            through: self.through_seq,
            revision: self.head_revision,
        };
        let captured = ProjectionBinding {
            agent_id: &head.agent_id,
            incarnation: &head.incarnation,
            evidence_generation: &head.evidence_generation,
            through: head.last_seq,
            revision: head.revision,
        };
        if !retained_projection_matches(
            self.format_version,
            &row,
            &captured,
            self.record.through_seq,
        ) {
            return Err(corrupt());
        }
        self.record
            .validate_aggregate(agent)
            .map_err(SandboxStoreError::Corrupt)?;
        Ok(self.record)
    }
}

const MAX_PROJECTION_BYTES: usize = 256 * 1024;
const MAX_EVIDENCE_UPSERTS: usize = 64 * 5;

pub struct ProjectionDelta {
    pub expected_revision: i64,
    pub expected_through: i64,
    pub projection: Document,
    pub evidence: Vec<Document>,
}

/// Check both retained heads and bind the source and result to the planned Agent.
// formal: blocked — Validate the retained heads and compare original Agent identity. | BSON and Agent | agent_log_strand_c::projection_delta_requires_exact_source_and_budget
pub fn require_projection_source(
    current: &Agent,
    next: &Agent,
    before: &Head,
    after: &Head,
    rows: i64,
    source: SourceFormat,
) -> Result<(), SandboxStoreError> {
    before.validate()?;
    after.validate()?;
    let revision_valid = match source {
        SourceFormat::Legacy => before.active_ordinal == 0 && after.revision == 1,
        SourceFormat::Segmented => before.revision.checked_add(1) == Some(after.revision),
    };
    if !revision_valid
        || before.agent_id != current.id.as_str()
        || current.id != next.id
        || before.incarnation != digest::incarnation(current)
        || after.agent_id != before.agent_id
        || after.incarnation != before.incarnation
        || after.evidence_generation != before.evidence_generation
        || after.last_seq.checked_sub(before.last_seq) != Some(rows)
        || u64::try_from(before.last_seq).ok() != Some(current.conversation.last_seq)
        || u64::try_from(after.last_seq).ok() != Some(next.conversation.last_seq)
    {
        return Err(corrupt());
    }
    Ok(())
}

/// Encode the projected aggregate and return validated evidence in key order.
// formal: blocked — Serialize BSON after the caller has coalesced and validated evidence. | BSON | agent_log_strand_c::projection_delta_requires_exact_source_and_budget
pub fn build_projection_delta(
    before: &Head,
    after: &Head,
    state: AgentLogProjectionState,
    evidence: BTreeMap<String, Document>,
) -> Result<ProjectionDelta, SandboxStoreError> {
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
    if bson::serialize_to_vec(&projection)
        .map_err(|_| corrupt())?
        .len()
        > MAX_PROJECTION_BYTES
        || evidence.len() > MAX_EVIDENCE_UPSERTS
        || evidence.values().any(|row| {
            bson::serialize_to_vec(row).map_or(true, |bytes| bytes.len() > MAX_PROJECTION_BYTES)
        })
    {
        return Err(corrupt());
    }
    Ok(ProjectionDelta {
        expected_revision: before.revision,
        expected_through: before.last_seq,
        projection,
        evidence: evidence.into_values().collect(),
    })
}
