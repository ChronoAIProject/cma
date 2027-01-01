//! Rebuild the writer's output facts using the same bounded private generation.
use super::super::{evidence::EvidenceRecord, projection_output as fold};
use super::rules::{index_resumes, tool_choice, IndexPosition, ToolChoice, ToolRecord};
use super::*;
use layer2_core::sandbox::{
    agent_output_index::{AgentOutputTool, AgentTurnOutputIndex},
    AgentLogEntry,
};

// formal: core — Resume the output index of the latest turn at the end of the checked prefix. | MongoDB driver | Read the exact turn fact, and start without an index before the first turn. | agent_log_segments::audit::rules::index_resumes
pub(super) async fn resume(
    database: &Database,
    progress: &Progress,
    staged: &Head,
    output: &Head,
) -> Result<Option<AgentTurnOutputIndex>, SandboxStoreError> {
    let Some(turn) = progress.completed.semantic.latest_turn else {
        return Ok(None);
    };
    let record = collect::lookup(
        database,
        staged,
        output,
        &persistence::Batch::default(),
        "turn_output",
        &turn.to_string(),
    )
    .await?
    .ok_or_else(corrupt)?;
    let EvidenceRecord::TurnOutput { index } = record else {
        return Err(corrupt());
    };
    let position = IndexPosition {
        turn: index.turn_sequence,
        through: index.through_sequence,
    };
    if !index_resumes(turn, progress.completed.checked_entries, Some(position)) {
        return Err(corrupt());
    }
    Ok(Some(index))
}

// formal: core — Give the output fold the stored state of the named tool call, or its absence. | MongoDB driver and layer2_core output index | Read the tool fact only inside a turn and refuse another kind of fact. | agent_log_segments::audit::rules::tool_choice
pub(super) async fn observe(
    database: &Database,
    staged: &Head,
    output: &Head,
    batch: &persistence::Batch,
    index: &mut Option<AgentTurnOutputIndex>,
    entry: &AgentLogEntry,
) -> Result<Vec<Document>, SandboxStoreError> {
    let call = fold::call_id(entry);
    let stored = if let (Some(index), Some(call)) = (index.as_ref(), call) {
        let key = fold::tool_key(index.turn_sequence, call);
        collect::lookup(database, staged, output, batch, "tool_output", &key).await?
    } else {
        None
    };
    let record = match &stored {
        None => ToolRecord::Absent,
        Some(EvidenceRecord::ToolOutput { tool }) => ToolRecord::Tool(tool),
        Some(_) => ToolRecord::Foreign,
    };
    let supplied = match tool_choice(call.is_some(), record) {
        ToolChoice::Uncalled => AgentOutputTool::None,
        ToolChoice::Absent => AgentOutputTool::Absent,
        ToolChoice::Stored(tool) => AgentOutputTool::Stored(tool),
        ToolChoice::Refused => return Err(corrupt()),
    };
    fold::fold(staged, index, entry, supplied)
}
