//! Domain output evidence shared by publication and invisible bootstrap.
use super::*;
use layer2_core::sandbox::{
    agent_output_index::{AgentOutputChange, AgentOutputTool, AgentTurnOutputIndex},
    AgentLogEntry, AgentLogKind,
};

use cma_core_store::{
    agent_log_reader_rules::{
        output_change_ordinal_matches, output_tool_counters_match, output_tool_item_matches,
    },
    agent_log_storage::publication_output::{self, tool_valid},
};

pub(in crate::store::agent_log_segments) use cma_core_store::agent_log_storage::publication_output::tool_key;

pub(in crate::store::agent_log_segments) fn call_id(entry: &AgentLogEntry) -> Option<&str> {
    match &entry.kind {
        AgentLogKind::ToolCallStarted { call_id, .. }
        | AgentLogKind::ToolCallUpdated { call_id, .. }
        | AgentLogKind::ToolOutputReported { call_id, .. } => Some(call_id),
        _ => None,
    }
}

fn change_valid(change: &AgentOutputChange) -> bool {
    let c = change;
    if c.turn_sequence == 0
        || c.source_sequence <= c.turn_sequence
        || c.before.validate(c.source_sequence - 1).is_err()
        || c.after.validate(c.source_sequence).is_err()
        || !output_change_ordinal_matches(
            c.ordinal,
            c.item_ordinal,
            c.source_sequence - c.turn_sequence,
            c.before.items,
            c.before.tool_finishes,
            c.before.text.deltas,
            c.after.items,
        )
    {
        return false;
    }
    match (&c.tool, c.message_ordinal) {
        (None, Some(_)) => c.valid_message_change(),
        (Some(tool), None) => {
            let start = tool.start_sequence == c.source_sequence;
            let finish = tool.terminal_sequence == Some(c.source_sequence);
            tool_valid(tool, c.source_sequence)
                && tool.turn_sequence == c.turn_sequence
                && tool.item_ordinal == c.item_ordinal
                && output_tool_item_matches(
                    start,
                    finish,
                    tool.output_sequence.is_none(),
                    c.before.text.is_open(),
                    c.item_ordinal,
                    c.before.items,
                )
                && output_tool_counters_match(
                    start,
                    finish,
                    (c.before.items, c.before.tool_starts, c.before.tool_finishes),
                    (c.after.items, c.after.tool_starts, c.after.tool_finishes),
                )
                && c.after.messages == c.before.messages
                && c.after.nonempty_messages == c.before.nonempty_messages
                && c.after.text == c.before.text
        }
        _ => false,
    }
}

pub(in crate::store::agent_log_segments) fn validate(
    evidence: &Evidence,
    through: u64,
) -> Result<bool, SandboxStoreError> {
    publication_output::validate(evidence, through, change_valid)
}

pub(in crate::store::agent_log_segments) fn document(
    head: &Head,
    record: EvidenceRecord,
) -> Result<Document, SandboxStoreError> {
    publication_output::document(head, record, change_valid)
}

/// Every row advances the current turn, even if it emits no output change.
/// A new turn ends the previous index at its immediately preceding sequence.
pub(in crate::store::agent_log_segments) fn fold(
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

#[cfg(test)]
#[path = "projection_output_tests.rs"]
mod tests;
