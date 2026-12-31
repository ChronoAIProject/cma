//! Domain output evidence shared by publication and invisible bootstrap.
use layer2_core::sandbox::agent_output_index::{
    AgentOutputTool, AgentToolOutputState, AgentTurnOutputIndex,
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind};
use mongodb::bson::{self, Document};

use super::evidence::output_row::{output_row_verdict, OutputRow, OutputRowVerdict};
use super::evidence::{identity, Evidence, EvidenceRecord};
use super::evidence_rules::{tool_chronology_is_valid, ToolChronology};
use super::{corrupt, Head};

// formal: no decision — Format the supplied turn ID and length-prefixed call ID.
pub fn tool_key(turn: u64, call: &str) -> String {
    format!("{turn}:{}:{call}", call.len())
}

// formal: blocked — Select the call identity from the legacy AgentLogKind variants. | layer2_core AgentLogKind | The boundary case reads each tool event and one other event. | agent_log_output_evidence::output_rows_follow_one_turn_and_refuse_another_record
pub fn call_id(entry: &AgentLogEntry) -> Option<&str> {
    match &entry.kind {
        AgentLogKind::ToolCallStarted { call_id, .. }
        | AgentLogKind::ToolCallUpdated { call_id, .. }
        | AgentLogKind::ToolOutputReported { call_id, .. } => Some(call_id),
        _ => None,
    }
}

// formal: core — Read the original tool sequence coordinates from the domain record. | layer2_core output index | Carry every stored coordinate and the source position into the rule. | agent_log_segments::evidence_rules::tool_chronology_is_valid
fn tool_valid(tool: &AgentToolOutputState, through: u64) -> bool {
    tool_chronology_is_valid(
        ToolChronology {
            turn: tool.turn_sequence,
            start: tool.start_sequence,
            item_ordinal: tool.item_ordinal,
            output: tool.output_sequence,
            terminal: tool.terminal_sequence,
        },
        through,
    )
}

/// Return false only for a non-output record with no numeric seek fields.
// formal: core — Give the domain verdict, the rendered key and the stored seek fields of the row to its rule. | agent_log_segments::evidence::output_row::output_row_verdict
pub(super) fn validate(e: &Evidence, through: u64) -> Result<bool, SandboxStoreError> {
    let key = match &e.record {
        EvidenceRecord::TurnOutput { index } => index.turn_sequence.to_string(),
        EvidenceRecord::OutputChange { change } => {
            format!("{}:{}", change.turn_sequence, change.ordinal)
        }
        EvidenceRecord::ToolOutput { tool } => tool_key(tool.turn_sequence, &tool.call_id),
        _ => String::new(),
    };
    let row = match &e.record {
        EvidenceRecord::TurnOutput { index } => OutputRow::Index {
            valid: index.validate().is_ok(),
            agent: (index.agent_id.as_str(), &e.agent_id),
            last: index.through_sequence,
            key: &key,
        },
        EvidenceRecord::OutputChange { change } => OutputRow::Change {
            valid: change.is_valid(),
            turn: change.turn_sequence,
            ordinal: change.ordinal,
            source: change.source_sequence,
            key: &key,
        },
        EvidenceRecord::ToolOutput { tool } => OutputRow::Tool {
            valid: tool_valid(tool, through),
            key: &key,
        },
        _ => OutputRow::Other,
    };
    match output_row_verdict(
        row,
        through,
        (&e.kind, &e.entity_key),
        (e.turn_sequence, e.change_ordinal),
    ) {
        OutputRowVerdict::Checked => Ok(true),
        OutputRowVerdict::NoOutput => Ok(false),
        OutputRowVerdict::Refused => Err(corrupt()),
    }
}

// formal: blocked — Build and check the existing BSON envelope and its serialized byte budget. | BSON | The record passes the same validation as a stored row. | agent_log_output_evidence::output_rows_follow_one_turn_and_refuse_another_record
pub fn document(head: &Head, record: EvidenceRecord) -> Result<Document, SandboxStoreError> {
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
    )?;
    let row = bson::serialize_to_document(&evidence).map_err(|_| corrupt())?;
    if bson::serialize_to_vec(&row).map_err(|_| corrupt())?.len() > 256 * 1024 {
        return Err(SandboxStoreError::Unavailable(
            "Agent output evidence exceeds its record budget".into(),
        ));
    }
    Ok(row)
}

/// Every row advances the current turn, even if it emits no output change.
/// A new turn ends the previous index at its immediately preceding sequence.
// formal: blocked — Advance the retained domain index and build its BSON output rows. | layer2_core output index and BSON | The domain index decides the transition. | agent_log_output_evidence::output_rows_follow_one_turn_and_refuse_another_record
pub fn fold(
    head: &Head,
    index: &mut Option<AgentTurnOutputIndex>,
    entry: &AgentLogEntry,
    tool: AgentOutputTool<'_>,
) -> Result<Vec<Document>, SandboxStoreError> {
    if matches!(entry.kind, AgentLogKind::TurnStarted { .. }) {
        *index = Some(AgentTurnOutputIndex::start(entry).map_err(SandboxStoreError::Corrupt)?);
        return Ok(vec![document(
            head,
            EvidenceRecord::TurnOutput {
                index: index.clone().ok_or_else(corrupt)?,
            },
        )?]);
    }
    let Some(index) = index else {
        return Ok(vec![]);
    };
    let delta = index
        .observe(entry, tool)
        .map_err(SandboxStoreError::Corrupt)?;
    let mut rows = vec![document(
        head,
        EvidenceRecord::TurnOutput {
            index: index.clone(),
        },
    )?];
    if let Some(change) = delta.change {
        rows.push(document(head, EvidenceRecord::OutputChange { change })?);
    }
    if let Some(tool) = delta.tool {
        rows.push(document(head, EvidenceRecord::ToolOutput { tool })?);
    }
    Ok(rows)
}
