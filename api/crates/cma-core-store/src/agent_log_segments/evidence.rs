//! Agent log evidence envelopes and indexable evidence rows.
use layer2_core::sandbox::agent_output_index::{
    AgentOutputChange, AgentToolOutputState, AgentTurnOutputIndex,
};
use layer2_core::sandbox::{
    store::SandboxStoreError, AgentLogEvidenceChange, AgentLogTurnFacts, AgentTranscriptRole,
};
use mongodb::bson::{self, Bson, Document};
use serde::{Deserialize, Serialize};

use super::{corrupt, projection_output, Head};

pub mod header;
pub mod key;
pub mod record;

use key::{KeySource, KeyValue};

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

// formal: core — Read an evidence row at the requested head. | BSON decode and stored identity formatting | Check the exact seek fields and decoded header, then validate the retained content. | agent_log_segments::evidence::header::record_allowed
pub fn read_evidence(
    head: &Head,
    kind: &str,
    key: &str,
    row: Document,
) -> Result<EvidenceRecord, SandboxStoreError> {
    let [turn, ordinal] = ["turn_sequence", "change_ordinal"].map(|field| match row.get(field) {
        None => header::SeekField::Absent,
        Some(Bson::Int64(_)) => header::SeekField::Int64,
        Some(_) => header::SeekField::Other,
    });
    if !header::seek_fields_allowed(kind, turn, ordinal) {
        return Err(corrupt());
    }
    let evidence: Evidence = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
    if !header::record_allowed(
        header::EvidenceHeader {
            identity: header::EvidenceIdentity {
                row_id: &evidence.id,
                agent: &evidence.agent_id,
                incarnation: &evidence.incarnation,
                generation: &evidence.evidence_generation,
                kind: &evidence.kind,
                key: &evidence.entity_key,
            },
            format: evidence.format_version,
            through: evidence.through_seq,
            revision: evidence.head_revision,
        },
        header::EvidenceIdentity {
            row_id: &identity(head, kind, key),
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            generation: &head.evidence_generation,
            kind,
            key,
        },
        (head.last_seq, head.revision),
    ) {
        return Err(corrupt());
    }
    validate_record(&evidence, evidence.through_seq as u64)?;
    Ok(evidence.record)
}

// formal: open — Match the retained domain record and check consistency of its stored seek fields. | layer2_core output and turn validators | The output and turn validators still need a joined rule. Legacy positions and kind and key comparisons use verified rules. | agent_log_segments::evidence::record::position_allowed
fn validate_record(evidence: &Evidence, through: u64) -> Result<(), SandboxStoreError> {
    use record::{position_allowed, LegacyPosition};

    if projection_output::validate(evidence, through)? {
        return Ok(());
    }
    let (source, valid) = match &evidence.record {
        EvidenceRecord::TurnOutput { .. }
        | EvidenceRecord::OutputChange { .. }
        | EvidenceRecord::ToolOutput { .. } => return Err(corrupt()),
        EvidenceRecord::Turn { facts } => (
            KeySource::Turn(facts.turn_sequence),
            facts.validate(through).is_ok(),
        ),
        EvidenceRecord::Message {
            sequence,
            turn_sequence,
            role,
        } => (
            KeySource::Message(*sequence),
            position_allowed(
                LegacyPosition::Message {
                    sequence: *sequence,
                    turn: *turn_sequence,
                    agent_role: *role == AgentTranscriptRole::Agent,
                },
                through,
            ),
        ),
        EvidenceRecord::Queued {
            sequence,
            consumed_by,
        } => (
            KeySource::Queued(*sequence),
            position_allowed(
                LegacyPosition::Queued {
                    sequence: *sequence,
                    consumed_by: *consumed_by,
                },
                through,
            ),
        ),
        EvidenceRecord::Approval {
            approval_id,
            request_sequence,
            turn_sequence,
            epoch,
        } => (
            KeySource::Approval(approval_id.clone()),
            position_allowed(
                LegacyPosition::Approval {
                    epoch: *epoch,
                    request: *request_sequence,
                    turn: *turn_sequence,
                },
                through,
            ),
        ),
        EvidenceRecord::Operation {
            operation_sequence,
            sequence,
        } => (
            KeySource::Operation(*operation_sequence),
            position_allowed(
                LegacyPosition::Operation {
                    origin: *operation_sequence,
                    sequence: *sequence,
                },
                through,
            ),
        ),
    };
    let (kind, key) = rendered_key(source);
    if !valid || !key::agrees((&evidence.kind, &evidence.entity_key), (kind, &key)) {
        return Err(corrupt());
    }
    Ok(())
}

/// Planning is shared with bootstrap/rebuild; only the later gated publication
/// transaction may persist these rows for an activated Agent.
// formal: core — Write the legacy evidence row. | Retained BSON record and Serde | Use the original payload and the verified kind and key coordinates. | agent_log_segments::evidence::key::project
pub fn plan(head: &Head, change: AgentLogEvidenceChange) -> Result<Document, SandboxStoreError> {
    use AgentLogEvidenceChange as Change;
    let (source, record) = match change {
        Change::Turn(facts) => (
            KeySource::Turn(facts.turn_sequence),
            EvidenceRecord::Turn { facts },
        ),
        Change::Message {
            sequence,
            turn_sequence,
            role,
        } => (
            KeySource::Message(sequence),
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
            KeySource::Queued(sequence),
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
            KeySource::Approval(approval_id.clone()),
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
            KeySource::Operation(operation_sequence),
            EvidenceRecord::Operation {
                operation_sequence,
                sequence,
            },
        ),
    };
    let (kind, key) = rendered_key(source);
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

// formal: core — Format the original numeric coordinate or carry the original text. | Rust formatter | Render only the selected key coordinates. | agent_log_segments::evidence::key::project
fn rendered_key(source: KeySource<String>) -> (&'static str, String) {
    let (kind, key) = key::project(source);
    let key = match key {
        KeyValue::Sequence(number) => number.to_string(),
        KeyValue::Text(text) => text,
    };
    (kind, key)
}
