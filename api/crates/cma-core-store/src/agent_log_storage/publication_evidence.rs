//! BSON formats and captured-head binding for retained projection evidence.

use layer2_core::sandbox::{
    agent_output_index::{AgentOutputChange, AgentToolOutputState, AgentTurnOutputIndex},
    store::SandboxStoreError,
    AgentLogTurnFacts, AgentTranscriptRole,
};
use mongodb::bson::{self, Document};
use serde::{Deserialize, Serialize};

use crate::{
    agent_log_reader_rules::{retained_evidence_matches, staged_insert_only, ProjectionBinding},
    agent_log_segments::{corrupt, Head},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    #[serde(rename = "_id")]
    pub id: String,
    pub format_version: i64,
    pub agent_id: String,
    pub incarnation: String,
    pub evidence_generation: String,
    pub kind: String,
    pub entity_key: String,
    pub through_seq: i64,
    pub head_revision: i64,
    pub record: EvidenceRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_sequence: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_ordinal: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum EvidenceRecord {
    TurnOutput {
        index: AgentTurnOutputIndex,
    },
    OutputChange {
        change: AgentOutputChange,
    },
    ToolOutput {
        tool: AgentToolOutputState,
    },
    Turn {
        facts: Box<AgentLogTurnFacts>,
    },
    Message {
        sequence: u64,
        turn_sequence: u64,
        role: AgentTranscriptRole,
    },
    Queued {
        sequence: u64,
        #[serde(deserialize_with = "crate::agent_log_segments::required_nullable")]
        consumed_by: Option<u64>,
    },
    Approval {
        approval_id: String,
        #[serde(deserialize_with = "crate::agent_log_segments::required_nullable")]
        request_sequence: Option<u64>,
        #[serde(deserialize_with = "crate::agent_log_segments::required_nullable")]
        turn_sequence: Option<u64>,
        epoch: u64,
    },
    Operation {
        operation_sequence: u64,
        sequence: u64,
    },
}

pub fn identity(head: &Head, kind: &str, key: &str) -> String {
    format!(
        "{}:{}:{}:{}:{}:{kind}:{}:{key}",
        head.agent_id.len(),
        head.agent_id,
        head.incarnation,
        head.evidence_generation.len(),
        head.evidence_generation,
        key.len()
    )
}

impl Evidence {
    /// Decode the wire row and bind it to the captured head before checking its payload.
    // formal: blocked — Decode the original BSON record and its seek fields. | BSON | agent_log_strand_c::projection_evidence_binds_exact_identity_and_bounded_progress
    pub fn read(
        head: &Head,
        kind: &str,
        key: &str,
        row: Document,
    ) -> Result<Self, SandboxStoreError> {
        if staged_insert_only(kind) {
            row.get_i64("turn_sequence").map_err(|_| corrupt())?;
            row.get_i64("change_ordinal").map_err(|_| corrupt())?;
        } else if row.contains_key("turn_sequence") || row.contains_key("change_ordinal") {
            return Err(corrupt());
        }
        let evidence: Self = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
        let row = ProjectionBinding {
            agent_id: &evidence.agent_id,
            incarnation: &evidence.incarnation,
            evidence_generation: &evidence.evidence_generation,
            through: evidence.through_seq,
            revision: evidence.head_revision,
        };
        let captured = ProjectionBinding {
            agent_id: &head.agent_id,
            incarnation: &head.incarnation,
            evidence_generation: &head.evidence_generation,
            through: head.last_seq,
            revision: head.revision,
        };
        let identity_matches = evidence.format_version == 1
            && evidence.id == identity(head, kind, key)
            && evidence.kind == kind
            && evidence.entity_key == key;
        if !retained_evidence_matches(evidence.format_version, &row, &captured, identity_matches) {
            return Err(corrupt());
        }
        Ok(evidence)
    }

    /// Check the typed non-output payload against its stored key and source position.
    // formal: blocked — Inspect the decoded payload and call the original turn-facts validator. | Agent projection payload | agent_log_strand_c::projection_payloads_require_bounded_original_positions
    pub fn validate_non_output(&self, through: u64) -> Result<(), SandboxStoreError> {
        let covered = |seq| seq > 0 && seq <= through;
        let (kind, key, valid) = match &self.record {
            EvidenceRecord::TurnOutput { .. }
            | EvidenceRecord::OutputChange { .. }
            | EvidenceRecord::ToolOutput { .. } => return Err(corrupt()),
            EvidenceRecord::Turn { facts } => (
                "turn",
                facts.turn_sequence.to_string(),
                facts.validate(through).is_ok(),
            ),
            EvidenceRecord::Message {
                sequence,
                turn_sequence,
                role,
            } => (
                "message",
                sequence.to_string(),
                covered(*sequence)
                    && covered(*turn_sequence)
                    && (*role != AgentTranscriptRole::Agent || sequence > turn_sequence),
            ),
            EvidenceRecord::Queued {
                sequence,
                consumed_by,
            } => (
                "queued",
                sequence.to_string(),
                covered(*sequence)
                    && consumed_by.is_none_or(|turn| covered(turn) && turn > *sequence),
            ),
            EvidenceRecord::Approval {
                approval_id,
                request_sequence,
                turn_sequence,
                epoch,
            } => (
                "approval",
                approval_id.clone(),
                *epoch <= through
                    && request_sequence.is_none_or(|seq| covered(seq) && seq > *epoch)
                    && turn_sequence.is_none_or(covered),
            ),
            EvidenceRecord::Operation {
                operation_sequence,
                sequence,
            } => (
                "operation",
                operation_sequence.to_string(),
                covered(*operation_sequence)
                    && covered(*sequence)
                    && sequence >= operation_sequence,
            ),
        };
        if !valid || kind != self.kind || key != self.entity_key {
            return Err(corrupt());
        }
        Ok(())
    }
}
