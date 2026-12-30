//! Agent log evidence envelopes and indexable evidence rows.
use layer2_core::sandbox::agent_output_index::{
    AgentOutputChange, AgentToolOutputState, AgentTurnOutputIndex,
};
use layer2_core::sandbox::{
    store::SandboxStoreError, AgentLogEvidenceChange, AgentLogTurnFacts, AgentTranscriptRole,
};
use mongodb::bson::{self, Document};
use serde::{Deserialize, Serialize};

use super::evidence_rules::evidence_position_is_valid;
use super::{corrupt, projection_output, Head};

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
        #[serde(deserialize_with = "super::required_nullable")]
        consumed_by: Option<u64>,
    },
    Approval {
        approval_id: String,
        #[serde(deserialize_with = "super::required_nullable")]
        request_sequence: Option<u64>,
        #[serde(deserialize_with = "super::required_nullable")]
        turn_sequence: Option<u64>,
        epoch: u64,
    },
    Operation {
        operation_sequence: u64,
        sequence: u64,
    },
}

// formal: no decision — Format the existing Agent, incarnation, generation, kind and key in their stored order.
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

// formal: blocked — Decode the BSON envelope and compare retained identities and counters.
pub fn read_evidence(
    head: &Head,
    kind: &str,
    key: &str,
    row: Document,
) -> Result<EvidenceRecord, SandboxStoreError> {
    if kind == "output_change" {
        row.get_i64("turn_sequence").map_err(|_| corrupt())?;
        row.get_i64("change_ordinal").map_err(|_| corrupt())?;
    } else if row.contains_key("turn_sequence") || row.contains_key("change_ordinal") {
        return Err(corrupt());
    }
    let evidence: Evidence = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
    if evidence.format_version != 1
        || evidence.id != identity(head, kind, key)
        || evidence.agent_id != head.agent_id
        || evidence.incarnation != head.incarnation
        || evidence.evidence_generation != head.evidence_generation
        || evidence.kind != kind
        || evidence.entity_key != key
        || !evidence_position_is_valid(
            evidence.through_seq,
            evidence.head_revision,
            head.last_seq,
            head.revision,
        )
    {
        return Err(corrupt());
    }
    validate_record(&evidence, evidence.through_seq as u64)?;
    Ok(evidence.record)
}

// formal: blocked — Match the retained domain record and check consistency of its stored seek fields.
fn validate_record(evidence: &Evidence, through: u64) -> Result<(), SandboxStoreError> {
    if projection_output::validate(evidence, through)? {
        return Ok(());
    }
    let covered = |seq| seq > 0 && seq <= through;
    let (kind, key, valid) = match &evidence.record {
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
            covered(*sequence) && consumed_by.is_none_or(|turn| covered(turn) && turn > *sequence),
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
            covered(*operation_sequence) && covered(*sequence) && sequence >= operation_sequence,
        ),
    };
    if !valid || kind != evidence.kind || key != evidence.entity_key {
        return Err(corrupt());
    }
    Ok(())
}

/// Planning is shared with bootstrap/rebuild; only the later gated publication
/// transaction may persist these rows for an activated Agent.
// formal: blocked — Select the legacy BSON tag and project the original domain change into the evidence row.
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
