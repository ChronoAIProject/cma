//! Retained semantic projection and its captured Agent log binding.

use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::bson::{self, Document};
use serde::{Deserialize, Serialize};

use crate::{
    agent_log_reader_rules::{retained_projection_matches, ProjectionBinding},
    agent_log_segments::{corrupt, Head},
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
