//! Retained semantic projection and its captured Agent log binding.

use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogProjectionState,
};
use mongodb::bson::{self, doc, Document};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::{publication_evidence, publication_plan::ensure_append_batch_size};
use crate::{
    agent_log_reader_rules::{
        projection_evidence_count_fits, projection_head_identity_matches,
        projection_revision_matches, projection_span_matches, retained_projection_matches,
        staged_record_fits, ProjectionBinding, SourceFormat,
    },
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
    if !projection_revision_matches(
        source,
        before.active_ordinal,
        before.revision,
        after.revision,
    ) || before.agent_id != current.id.as_str()
        || current.id != next.id
        || before.incarnation != digest::incarnation(current)
        || !projection_head_identity_matches(
            (
                &before.agent_id,
                &before.incarnation,
                &before.evidence_generation,
            ),
            (
                &after.agent_id,
                &after.incarnation,
                &after.evidence_generation,
            ),
        )
        || !projection_span_matches(
            before.last_seq,
            after.last_seq,
            current.conversation.last_seq,
            next.conversation.last_seq,
            rows,
        )
    {
        return Err(corrupt());
    }
    Ok(())
}

/// Fold the complete append, then read back the final value for each evidence key.
/// Repeated facts in one append are coalesced before validating the final BSON rows.
// formal: blocked — Fold Agent log facts and coalesce BSON documents in the original ordered map. | Agent fold and BSON | delta_coalesces_incomplete_turn_intermediates_before_validating_evidence
pub fn plan_publication_projection(
    current: &Agent,
    next: &Agent,
    before: &Head,
    after: &Head,
    state: &AgentLogProjectionState,
    logs: &[AgentLogEntry],
    source: SourceFormat,
) -> Result<ProjectionDelta, SandboxStoreError> {
    ensure_append_batch_size(logs.len())?;
    require_projection_source(current, next, before, after, logs.len() as i64, source)?;
    let (state, changes) = state
        .plan_publication(current, next, logs)
        .map_err(SandboxStoreError::Corrupt)?;
    let mut evidence = BTreeMap::new();
    for change in changes {
        let row = publication_evidence::plan(after, change)?;
        let key = row.get_str("_id").map_err(|_| corrupt())?.to_owned();
        evidence.insert(key, row);
    }
    for row in evidence.values() {
        publication_evidence::read_evidence(
            after,
            row.get_str("kind").map_err(|_| corrupt())?,
            row.get_str("entity_key").map_err(|_| corrupt())?,
            row.clone(),
        )?;
    }
    build_projection_delta(before, after, state, evidence)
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
    if !staged_record_fits(
        bson::serialize_to_vec(&projection)
            .map_err(|_| corrupt())?
            .len(),
    ) || !projection_evidence_count_fits(evidence.len())
        || evidence.values().any(|row| {
            bson::serialize_to_vec(row).map_or(true, |bytes| !staged_record_fits(bytes.len()))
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

/// Match the retained projection by its original Agent key.
// formal: blocked — Encode the indexed BSON equality. | BSON | agent_log_strand_c::projection_point_filters_keep_exact_identity
pub fn projection_point_filter(head: &Head) -> Document {
    doc! { "_id": &head.agent_id }
}
