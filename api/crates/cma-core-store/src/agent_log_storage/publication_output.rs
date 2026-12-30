//! Indexed output evidence keys, validation and BSON encoding.

use layer2_core::sandbox::{
    agent_output_index::{AgentOutputChange, AgentToolOutputState},
    store::SandboxStoreError,
};
use mongodb::bson::{self, Document};

use super::publication_evidence::{identity, Evidence, EvidenceRecord};
use crate::{
    agent_log_reader_rules::{output_seek_matches, staged_record_fits, tool_position_matches},
    agent_log_segments::{corrupt, Head, MAX_SEQUENCE},
};

/// Include the UTF-8 byte count so separator characters cannot alias a key.
// formal: blocked — Format the tool key using the original byte lengths. | String formatting | agent_log_strand_c::tool_evidence_preserves_source_position_and_key
pub fn tool_key(turn: u64, call: &str) -> String {
    format!("{turn}:{}:{call}", call.len())
}

/// Bind an output item to its original turn and captured source interval.
// formal: blocked — Observe the positions in the stored tool record. | Agent output record | agent_log_strand_c::tool_evidence_preserves_source_position_and_key
pub fn tool_valid(tool: &AgentToolOutputState, through: u64) -> bool {
    tool_position_matches(
        tool.turn_sequence,
        tool.start_sequence,
        tool.item_ordinal,
        tool.output_sequence,
        tool.terminal_sequence,
        through,
        MAX_SEQUENCE as u64,
    )
}

/// Return false only for a non-output record with no numeric seek fields.
// formal: blocked — Observe the original indexed output payload and BSON key. | BSON and Agent output | output_envelopes_keep_numeric_seek_keys_and_reject_corrupt_counters
pub fn validate(
    e: &Evidence,
    through: u64,
    change_valid: impl Fn(&AgentOutputChange) -> bool,
) -> Result<bool, SandboxStoreError> {
    let (kind, key, valid) = match &e.record {
        EvidenceRecord::TurnOutput { index } => (
            "turn_output",
            index.turn_sequence.to_string(),
            index.validate().is_ok()
                && index.agent_id.as_str() == e.agent_id
                && index.through_sequence <= through,
        ),
        EvidenceRecord::OutputChange { change } => (
            "output_change",
            format!("{}:{}", change.turn_sequence, change.ordinal),
            change_valid(change)
                && output_seek_matches(
                    change.turn_sequence,
                    change.ordinal,
                    e.turn_sequence,
                    e.change_ordinal,
                    change.source_sequence,
                    through,
                ),
        ),
        EvidenceRecord::ToolOutput { tool } => (
            "tool_output",
            tool_key(tool.turn_sequence, &tool.call_id),
            tool_valid(tool, through),
        ),
        _ => {
            return if e.turn_sequence.is_none() && e.change_ordinal.is_none() {
                Ok(false)
            } else {
                Err(corrupt())
            };
        }
    };
    if !valid
        || e.kind != kind
        || e.entity_key != key
        || (kind != "output_change" && (e.turn_sequence.is_some() || e.change_ordinal.is_some()))
    {
        return Err(corrupt());
    }
    Ok(true)
}

// formal: blocked — Encode the indexed record in its original BSON shape and order. | BSON | agent_log_strand_c::output_evidence_requires_exact_seek_fields_and_source
pub fn document(
    head: &Head,
    record: EvidenceRecord,
    change_valid: impl Fn(&AgentOutputChange) -> bool,
) -> Result<Document, SandboxStoreError> {
    let (kind, key, turn_sequence, change_ordinal) = match &record {
        EvidenceRecord::TurnOutput { index } => {
            ("turn_output", index.turn_sequence.to_string(), None, None)
        }
        EvidenceRecord::OutputChange { change } => (
            "output_change",
            format!("{}:{}", change.turn_sequence, change.ordinal),
            Some(i64::try_from(change.turn_sequence).map_err(|_| corrupt())?),
            Some(i64::try_from(change.ordinal).map_err(|_| corrupt())?),
        ),
        EvidenceRecord::ToolOutput { tool } => (
            "tool_output",
            tool_key(tool.turn_sequence, &tool.call_id),
            None,
            None,
        ),
        _ => return Err(corrupt()),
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
        turn_sequence,
        change_ordinal,
    };
    validate(
        &evidence,
        u64::try_from(head.last_seq).map_err(|_| corrupt())?,
        change_valid,
    )?;
    let row = bson::serialize_to_document(&evidence).map_err(|_| corrupt())?;
    if !staged_record_fits(bson::serialize_to_vec(&row).map_err(|_| corrupt())?.len()) {
        return Err(SandboxStoreError::Unavailable(
            "Agent output evidence exceeds its record budget".into(),
        ));
    }
    Ok(row)
}
