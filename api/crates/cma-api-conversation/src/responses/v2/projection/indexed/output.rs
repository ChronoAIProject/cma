use super::*;
use crate::replay_rules::{
    indexed_delta, indexed_events, indexed_final_item, indexed_frame_number, indexed_start,
    indexed_text_source, indexed_tool_changed, indexed_tool_cut, indexed_tool_start,
    indexed_unique, visible_ordinal, IndexedTextSource, IndexedTool,
};
use layer2_core::sandbox::AgentLogKind;

// formal: no decision — Forward each certified source point to the original tool projection.
async fn tool_projection(
    source: &mut AgentOutputObservation<'_>,
    tool: &AgentToolOutputState,
) -> Result<OutputProjection, AgentReadError> {
    let rows = source.tool_points(tool).await?;
    let mut projection = OutputProjection::at(
        usize::try_from(tool.item_ordinal).map_err(|_| corrupt())?,
        0,
    );
    for row in rows {
        let kind = row.kind.ok_or_else(corrupt)?;
        projection.observe(&kind, &source.metadata().agent_id, tool.turn_sequence);
    }
    Ok(projection)
}

// formal: core — Derive the visible item number and require the actual text transition. | replay_rules::visible_ordinal
async fn message_projection(
    source: &mut AgentOutputObservation<'_>,
    change: &AgentOutputChange,
) -> Result<OutputProjection, AgentReadError> {
    let rows = source.points(&[change.source_sequence]).await?;
    let kind = rows
        .first()
        .and_then(|r| r.kind.as_ref())
        .ok_or_else(corrupt)?;
    let message = change.message_ordinal.ok_or_else(corrupt)?;
    let item = visible_ordinal(source.includes_tool_output(), change.item_ordinal, message);
    let ordinal = usize::try_from(item).map_err(|_| corrupt())?;
    let mut projection =
        OutputProjection::at(ordinal, usize::try_from(message).map_err(|_| corrupt())?);
    let agent = &source.metadata().agent_id;
    let turn = change.turn_sequence;
    match kind {
        AgentLogKind::AgentMessageDelta { offset, content }
            if crate::replay_rules::indexed_text_delta_matches(
                *offset,
                content.len(),
                (change.before.text.deltas, change.before.text.open_bytes),
                (change.after.text.deltas, change.after.text.open_bytes),
            ) =>
        {
            let item = projection.message_item(agent, turn, "in_progress", "");
            if indexed_start(*offset) {
                projection.open_message(ordinal, &item);
            }
            projection.text_delta(ordinal, &item.id, content);
        }
        AgentLogKind::AgentMessage { content } => {
            match crate::replay_rules::indexed_final_text(
                content.len(),
                change.before.text.open_bytes,
                (change.before.messages, change.before.nonempty_messages),
                (change.after.messages, change.after.nonempty_messages),
            ) {
                Some(crate::replay_rules::FinalText::CloseOpen) => {
                    let item = projection.message_item(agent, turn, "completed", content);
                    projection.finish_message(ordinal, &item);
                    projection.items.push(V2OutputItem::Message(item));
                }
                Some(crate::replay_rules::FinalText::Standalone) => {
                    projection.observe(kind, agent, turn);
                }
                None => return Err(corrupt()),
            }
        }
        _ => return Err(corrupt()),
    }
    Ok(projection)
}

// formal: core — Match the current tool start and item to the original change. | replay_rules::indexed_tool_position_matches
async fn current_tool(
    source: &mut AgentOutputObservation<'_>,
    change: &AgentOutputChange,
    original: &AgentToolOutputState,
) -> Result<AgentToolOutputState, AgentReadError> {
    let tool = source.tool(&original.call_id).await?;
    if !crate::replay_rules::indexed_tool_position_matches(
        (original.start_sequence, change.item_ordinal),
        (tool.start_sequence, tool.item_ordinal),
    ) {
        return Err(corrupt());
    }
    Ok(tool)
}

// formal: no decision — Borrow each coordinate in the original tool state.
fn tool_coordinates(tool: &AgentToolOutputState) -> IndexedTool<'_> {
    IndexedTool {
        call: &tool.call_id,
        turn: tool.turn_sequence,
        item: tool.item_ordinal,
        start: tool.start_sequence,
        output: tool.output_sequence,
        terminal: tool.terminal_sequence,
    }
}

// formal: core — Revalidate the current tool points on any change and always validate the original. | replay_rules::indexed_tool_changed
pub(super) async fn validate_tool_change(
    source: &mut AgentOutputObservation<'_>,
    change: &AgentOutputChange,
    tool: &AgentToolOutputState,
) -> Result<(), AgentReadError> {
    if indexed_tool_start(tool.start_sequence, change.source_sequence) {
        let current = current_tool(source, change, tool).await?;
        if indexed_tool_changed(tool_coordinates(tool), tool_coordinates(&current)) {
            source.tool_points(&current).await?;
        }
    }
    source.tool_points(tool).await?;
    Ok(())
}

// formal: core — Follow the correct current source and require one matching output item. | replay_rules::indexed_final_item
pub(in crate::responses) async fn current_item(
    source: &mut AgentOutputObservation<'_>,
    change: &AgentOutputChange,
) -> Result<V2OutputItem, AgentReadError> {
    let mut projection = if let Some(original) = &change.tool {
        let tool = current_tool(source, change, original).await?;
        tool_projection(source, &tool).await?
    } else if indexed_delta(change.before.text.deltas, change.after.text.deltas) {
        let ordinal = change.message_ordinal.ok_or_else(corrupt)?;
        let totals = source.metadata().index.as_ref().ok_or_else(corrupt)?.totals;
        match indexed_text_source(ordinal, totals.messages, totals.text.is_open()) {
            Some(IndexedTextSource::Finalized(ordinal)) => {
                let final_change = seek_message(source, ordinal).await?;
                if !indexed_final_item(
                    change.item_ordinal,
                    final_change.item_ordinal,
                    final_change.before.text.open_bytes,
                ) {
                    return Err(corrupt());
                }
                message_projection(source, &final_change).await?
            }
            Some(IndexedTextSource::Open) => {
                let text = source.open_message().await?;
                let projection = OutputProjection::at(
                    usize::try_from(change.item_ordinal).map_err(|_| corrupt())?,
                    usize::try_from(ordinal).map_err(|_| corrupt())?,
                );
                return Ok(V2OutputItem::Message(projection.message_item(
                    &source.metadata().agent_id,
                    change.turn_sequence,
                    "in_progress",
                    &text,
                )));
            }
            None => return Err(corrupt()),
        }
    } else {
        message_projection(source, change).await?
    };
    if !indexed_unique(projection.items.len()) {
        return Err(corrupt());
    }
    Ok(projection.items.remove(0))
}

// formal: core — Check tool visibility, original coordinates, event count and assigned sequence. | replay_rules::indexed_events
pub(in crate::responses) async fn change_events(
    source: &mut AgentOutputObservation<'_>,
    change: &AgentOutputChange,
) -> Result<Vec<Value>, AgentReadError> {
    let includes_tools = source.includes_tool_output();
    let mut projection = if let Some(tool) = &change.tool {
        if !includes_tools {
            validate_tool_change(source, change, tool).await?;
            return Ok(Vec::new());
        }
        let mut projection = tool_projection(source, tool).await?;
        let cut = indexed_tool_cut(
            tool.start_sequence,
            tool.terminal_sequence,
            change.source_sequence,
            projection.events.len(),
        )
        .ok_or_else(corrupt)?;
        projection.events.drain(..cut);
        projection
    } else {
        message_projection(source, change).await?
    };
    let before = event_count(&change.before, includes_tools)?;
    let after = event_count(&change.after, includes_tools)?;
    if !indexed_events(before, after, projection.events.len()) {
        return Err(corrupt());
    }
    for (offset, event) in projection.events.iter_mut().enumerate() {
        event["sequence_number"] = indexed_frame_number(before, offset)
            .ok_or_else(corrupt)?
            .into();
    }
    Ok(projection.events)
}
