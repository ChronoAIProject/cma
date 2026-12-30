//! BSON formats and captured-head binding for retained projection evidence.

use layer2_core::sandbox::{
    agent_output_index::{AgentOutputChange, AgentToolOutputState, AgentTurnOutputIndex},
    store::SandboxStoreError,
    AgentLogEvidenceChange, AgentLogTurnFacts, AgentTranscriptRole,
};
use mongodb::bson::{self, doc, Bson, Document};
use serde::{Deserialize, Serialize};

use crate::{
    agent_log_reader_rules::{
        evidence_approval_matches, evidence_message_matches, evidence_operation_matches,
        evidence_queue_matches, evidence_seek_fields_match, retained_evidence_matches,
        staged_insert_only, EvidenceSeekField, ProjectionBinding,
    },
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
        let seek = |field| match row.get(field) {
            Some(Bson::Int64(_)) => EvidenceSeekField::Int64,
            Some(_) => EvidenceSeekField::Other,
            None => EvidenceSeekField::Missing,
        };
        if !evidence_seek_fields_match(
            staged_insert_only(kind),
            seek("turn_sequence"),
            seek("change_ordinal"),
        ) {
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
                evidence_message_matches(
                    *sequence,
                    *turn_sequence,
                    *role == AgentTranscriptRole::Agent,
                    through,
                ),
            ),
            EvidenceRecord::Queued {
                sequence,
                consumed_by,
            } => (
                "queued",
                sequence.to_string(),
                evidence_queue_matches(*sequence, *consumed_by, through),
            ),
            EvidenceRecord::Approval {
                approval_id,
                request_sequence,
                turn_sequence,
                epoch,
            } => (
                "approval",
                approval_id.clone(),
                evidence_approval_matches(*epoch, *request_sequence, *turn_sequence, through),
            ),
            EvidenceRecord::Operation {
                operation_sequence,
                sequence,
            } => (
                "operation",
                operation_sequence.to_string(),
                evidence_operation_matches(*operation_sequence, *sequence, through),
            ),
        };
        if !valid || kind != self.kind || key != self.entity_key {
            return Err(corrupt());
        }
        Ok(())
    }
}

// formal: blocked — Decode the existing BSON and verify the selected typed payload. | BSON and Agent projection state | agent_log_strand_c::projection_payloads_require_bounded_original_positions
pub fn read_evidence(
    head: &Head,
    kind: &str,
    key: &str,
    row: Document,
) -> Result<EvidenceRecord, SandboxStoreError> {
    let evidence = Evidence::read(head, kind, key, row)?;
    validate_record(&evidence, evidence.through_seq as u64)?;
    Ok(evidence.record)
}

fn validate_record(evidence: &Evidence, through: u64) -> Result<(), SandboxStoreError> {
    if super::publication_output::validate(evidence, through)? {
        return Ok(());
    }
    evidence.validate_non_output(through)
}

/// Planning is shared with bootstrap/rebuild; only the later gated publication
/// transaction may persist these rows for an activated Agent.
// formal: blocked — Encode the retained payload with its original kind and entity key. | BSON and Agent projection state | agent_log_strand_c::projection_payloads_require_bounded_original_positions
pub fn plan(head: &Head, change: AgentLogEvidenceChange) -> Result<Document, SandboxStoreError> {
    use AgentLogEvidenceChange as Change;
    let (kind, key, record) = match change {
        Change::Turn(facts) => (
            "turn",
            facts.turn_sequence.to_string(),
            EvidenceRecord::Turn { facts },
        ),
        Change::Message {
            sequence,
            turn_sequence,
            role,
        } => (
            "message",
            sequence.to_string(),
            EvidenceRecord::Message {
                sequence,
                turn_sequence,
                role,
            },
        ),
        Change::Queued {
            sequence,
            consumed_by,
        } => (
            "queued",
            sequence.to_string(),
            EvidenceRecord::Queued {
                sequence,
                consumed_by,
            },
        ),
        Change::Approval {
            approval_id,
            request_sequence,
            turn_sequence,
            epoch,
        } => (
            "approval",
            approval_id.clone(),
            EvidenceRecord::Approval {
                approval_id,
                request_sequence,
                turn_sequence,
                epoch,
            },
        ),
        Change::Operation {
            operation_sequence,
            sequence,
        } => (
            "operation",
            operation_sequence.to_string(),
            EvidenceRecord::Operation {
                operation_sequence,
                sequence,
            },
        ),
    };
    let evidence = Evidence {
        id: identity(head, kind, &key),
        format_version: 1,
        agent_id: head.agent_id.clone(),
        incarnation: head.incarnation.clone(),
        evidence_generation: head.evidence_generation.clone(),
        kind: kind.into(),
        entity_key: key,
        through_seq: head.last_seq,
        head_revision: head.revision,
        record,
        turn_sequence: None,
        change_ordinal: None,
    };
    bson::serialize_to_document(&evidence).map_err(|_| corrupt())
}

/// Match the exact retained evidence key within the captured source generation.
// formal: blocked — Encode the indexed BSON equalities in their original order. | BSON | agent_log_strand_c::projection_point_filters_keep_exact_identity
pub fn evidence_point_filter(head: &Head, kind: &str, key: &str) -> Document {
    doc! {
        "agent_id": &head.agent_id,
        "incarnation": &head.incarnation,
        "evidence_generation": &head.evidence_generation,
        "kind": kind,
        "entity_key": key,
    }
}
