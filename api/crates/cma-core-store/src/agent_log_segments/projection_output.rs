//! Domain output evidence shared by publication and invisible bootstrap.
use layer2_core::sandbox::agent_output_index::{
    AgentOutputTool, AgentToolOutputState, AgentTurnOutputIndex,
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry};
use mongodb::bson::{self, Document};

use super::evidence::output_row::{output_row_verdict, OutputRow, OutputRowVerdict};
use super::evidence::{identity, Evidence, EvidenceRecord};
use super::evidence_rules::{tool_chronology_is_valid, ToolChronology};
use super::output_record_rules::{
    output_fold_step, output_record_row, output_row_fits, output_rows, FoldStep, OutputKey,
    RecordCase,
};
use super::{corrupt, Head};
use crate::agent_log_codec::log_event;

// formal: no decision — Format the supplied turn ID and length-prefixed call ID.
pub fn tool_key(turn: u64, call: &str) -> String {
    format!("{turn}:{}:{call}", call.len())
}

// formal: no decision — Borrow the call name that the domain reads from the entry.
pub fn call_id(entry: &AgentLogEntry) -> Option<&str> {
    entry.output_call()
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

// formal: core — Borrow the record under its own kind with the fields of its key. | BSON and Layer 2 output index | Every value is passed as stored and the answer is returned unchanged. | agent_log_segments::output_record_rules::output_record_row
fn record_case(record: &EvidenceRecord) -> RecordCase<u64, (u64, u64), (u64, &str)> {
    match record {
        EvidenceRecord::TurnOutput { index } => RecordCase::TurnOutput(index.turn_sequence),
        EvidenceRecord::OutputChange { change } => {
            RecordCase::OutputChange((change.turn_sequence, change.ordinal))
        }
        EvidenceRecord::ToolOutput { tool } => {
            RecordCase::ToolOutput((tool.turn_sequence, &tool.call_id))
        }
        EvidenceRecord::Turn { .. } => RecordCase::Turn,
        EvidenceRecord::Message { .. } => RecordCase::Message,
        EvidenceRecord::Queued { .. } => RecordCase::Queued,
        EvidenceRecord::Approval { .. } => RecordCase::Approval,
        EvidenceRecord::Operation { .. } => RecordCase::Operation,
    }
}

// formal: core — Move the record under its own kind. | BSON and Layer 2 output index | Every value is passed as stored and the answer is returned unchanged. | agent_log_segments::output_record_rules::stored_tool_row
pub(super) fn tool_case(record: EvidenceRecord) -> RecordCase<(), (), AgentToolOutputState> {
    match record {
        EvidenceRecord::TurnOutput { .. } => RecordCase::TurnOutput(()),
        EvidenceRecord::OutputChange { .. } => RecordCase::OutputChange(()),
        EvidenceRecord::ToolOutput { tool } => RecordCase::ToolOutput(tool),
        EvidenceRecord::Turn { .. } => RecordCase::Turn,
        EvidenceRecord::Message { .. } => RecordCase::Message,
        EvidenceRecord::Queued { .. } => RecordCase::Queued,
        EvidenceRecord::Approval { .. } => RecordCase::Approval,
        EvidenceRecord::Operation { .. } => RecordCase::Operation,
    }
}

// formal: core — Write the chosen kind, key and position into the BSON envelope and pass its size on. | BSON and Layer 2 output index | Also decided by agent_log_segments::output_record_rules::output_row_fits. | agent_log_segments::output_record_rules::output_record_row
pub fn document(head: &Head, record: EvidenceRecord) -> Result<Document, SandboxStoreError> {
    let row = output_record_row(record_case(&record)).ok_or_else(corrupt)?;
    let (kind, position) = (row.kind, row.position);
    let key = match row.key {
        OutputKey::Turn(turn) => turn.to_string(),
        OutputKey::Change { turn, ordinal } => format!("{turn}:{ordinal}"),
        OutputKey::Tool { turn, call } => tool_key(turn, call),
    };
    let (turn_sequence, change_ordinal) = position.unzip();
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
    let bytes = bson::serialize_to_vec(&row).map_err(|_| corrupt())?.len();
    if !output_row_fits(bytes) {
        return Err(SandboxStoreError::Unavailable(
            "Agent output evidence exceeds its record budget".into(),
        ));
    }
    Ok(row)
}

/// Every row advances the current turn, even if it emits no output change.
/// A new turn ends the previous index at its immediately preceding sequence.
// formal: core — Start or advance the index as told and build the rows that the domain returned. | BSON and Layer 2 output index | Also decided by agent_log_segments::output_record_rules::output_rows. | agent_log_segments::output_record_rules::output_fold_step
pub fn fold(
    head: &Head,
    index: &mut Option<AgentTurnOutputIndex>,
    entry: &AgentLogEntry,
    tool: AgentOutputTool<'_>,
) -> Result<Vec<Document>, SandboxStoreError> {
    match output_fold_step(log_event(&entry.kind), index.as_mut()) {
        FoldStep::Skip => Ok(vec![]),
        FoldStep::Start => {
            let started = AgentTurnOutputIndex::start(entry).map_err(SandboxStoreError::Corrupt)?;
            *index = Some(started.clone());
            let row = document(head, EvidenceRecord::TurnOutput { index: started })?;
            Ok(output_rows(row, None, None))
        }
        FoldStep::Advance(index) => {
            let delta = index
                .observe(entry, tool)
                .map_err(SandboxStoreError::Corrupt)?;
            let current = index.clone();
            let row = document(head, EvidenceRecord::TurnOutput { index: current })?;
            let change = delta
                .change
                .map(|change| document(head, EvidenceRecord::OutputChange { change }))
                .transpose()?;
            let tool = delta
                .tool
                .map(|tool| document(head, EvidenceRecord::ToolOutput { tool }))
                .transpose()?;
            Ok(output_rows(row, change, tool))
        }
    }
}
