//! Public projection over certified source points, never a reconstructed log.
use super::*;
use crate::replay_rules::{
    change_read, change_seek, hidden_row, indexed_advance, indexed_bytes, indexed_event_count,
    indexed_message, indexed_messages, indexed_midpoint, indexed_more, indexed_probe, indexed_seek, message_seek,
    output_budget, ChangeRead, HiddenRow, IndexedReplayCounts,
};
use crate::responses::v2::{output::OutputProjection, V2OutputItem};
use layer2_core::sandbox::agent_output_index::{
    AgentOutputChange, AgentOutputTotals, AgentToolOutputState,
};
use layer2_core::sandbox::store::indexed::OUTPUT_PAGE_BYTES;
use layer2_core::sandbox::{AgentOutputObservation, AgentReadError};

mod metadata;
mod output;

#[track_caller]
// formal: no decision — Record the projection site and return the fixed source corruption.
pub(in crate::responses) fn corrupt() -> AgentReadError {
    layer2_core::dependency_diagnostics::response_integrity::Branch::Projection.record();
    AgentReadError::Corrupt("certified output does not match its original source".into())
}

/// Exact durable event cardinality, independent of payload bytes or lifetime.
// formal: core — Project certified counters into indexed_event_count and record the projection diagnostic on refusal. | indexed_event_count_rule
pub(in crate::responses) fn event_count(
    t: &AgentOutputTotals,
    includes_tools: bool,
) -> Result<u64, AgentReadError> {
    indexed_event_count(
        &IndexedReplayCounts {
            messages: t.messages,
            nonempty_messages: t.nonempty_messages,
            text_deltas: t.text.deltas,
            finished_deltas: t.text.finished,
            open_text_bytes: t.text.open_bytes,
            tool_starts: t.tool_starts,
            tool_finishes: t.tool_finishes,
        },
        includes_tools,
    )
    .ok_or_else(corrupt)
}

pub(in crate::responses) use metadata::project_metadata;
pub(in crate::responses) use output::{change_events, current_item};

pub(in crate::responses) struct OutputPage {
    pub items: Vec<V2OutputItem>,
    pub next: u64,
    pub more: bool,
}

// formal: core — Verify hidden rows before seeking or returning and require the exact visible ordinal. | replay_rules::hidden_row
pub(in crate::responses) async fn output_page(
    source: &mut AgentOutputObservation<'_>,
    from: u64,
) -> Result<OutputPage, AgentReadError> {
    if source.includes_tool_output() {
        return output_change_page(source, from).await;
    }

    let index = source.metadata().index.as_ref().ok_or_else(corrupt)?;
    let total = index.changes;
    let messages = message_items(&index.totals)?;
    let Some(first) = source.changes(from, 1).await?.pop() else {
        return Ok(terminal_page(total));
    };
    let message = message_items(&first.before)?;
    let row = match hidden_row(message, message_items(&first.after)?, messages) {
        HiddenRow::Visible => first,
        action => {
            if let Some(tool) = &first.tool {
                output::validate_tool_change(source, &first, tool).await?;
            } else {
                change_events(source, &first).await?;
            }
            if action == HiddenRow::VerifyAndFinish {
                return Ok(terminal_page(total));
            }
            let start = from.checked_add(1).ok_or_else(corrupt)?;
            let position =
                seek_change(source, start, message, |row| message_items(&row.after)).await?;
            source
                .changes(position, 1)
                .await?
                .pop()
                .ok_or_else(corrupt)?
        }
    };
    let after = message_items(&row.after)?;
    if !indexed_message(message, row.message_ordinal, after) {
        return Err(corrupt());
    }
    Ok(OutputPage {
        items: vec![bounded_item(source, &row).await?],
        next: row.ordinal.checked_add(1).ok_or_else(corrupt)?,
        more: indexed_more(Some(after), messages),
    })
}

// formal: core — Count the stored messages and any open text. | replay_rules::indexed_messages
fn message_items(totals: &AgentOutputTotals) -> Result<u64, AgentReadError> {
    indexed_messages(totals.messages, totals.text.open_bytes).ok_or_else(corrupt)
}

// formal: no decision — Build the empty terminal page at the original index position.
fn terminal_page(next: u64) -> OutputPage {
    OutputPage {
        items: Vec::new(),
        next,
        more: false,
    }
}

// formal: core — Reserve the original item envelope before release. | replay_rules::output_budget
async fn bounded_item(
    source: &mut AgentOutputObservation<'_>,
    change: &AgentOutputChange,
) -> Result<V2OutputItem, AgentReadError> {
    let item = current_item(source, change).await?;
    let size = serde_json::to_vec(&item).map_err(|_| corrupt())?.len();
    if !output_budget(Some(size), OUTPUT_PAGE_BYTES) {
        return Err(AgentReadError::Unavailable(
            "one output item exceeds the page budget".into(),
        ));
    }
    Ok(item)
}

// formal: core — Keep visibility, source verification and item count in the original order. | replay_rules::change_read
async fn output_change_page(
    source: &mut AgentOutputObservation<'_>,
    from: u64,
) -> Result<OutputPage, AgentReadError> {
    let index = source.metadata().index.as_ref().ok_or_else(corrupt)?;
    let total = index.changes;
    let includes_tools = source.includes_tool_output();
    let deltas = index.totals.text.deltas;
    let Some(mut change) = source.changes(from, 1).await?.pop() else {
        return Ok(terminal_page(total));
    };
    if change_seek(
        includes_tools,
        deltas,
        change.before.items,
        change.after.items,
    ) {
        let position = seek_change(
            source,
            from.checked_add(1).ok_or_else(corrupt)?,
            change.after.items,
            |row| Ok(row.after.items),
        )
        .await?;
        let Some(next) = source.changes(position, 1).await?.pop() else {
            return Ok(terminal_page(total));
        };
        change = next;
    }
    let mut items = Vec::new();
    match change_read(
        includes_tools,
        change.tool.as_ref(),
        change.before.items,
        change.after.items,
    ) {
        ChangeRead::ValidateTool => {
            let tool = change.tool.as_ref().ok_or_else(corrupt)?;
            output::validate_tool_change(source, &change, tool).await?;
        }
        ChangeRead::Include => items.push(bounded_item(source, &change).await?),
        ChangeRead::Verify => {
            change_events(source, &change).await?;
        }
        ChangeRead::Skip => {}
    }
    let next = change.ordinal.checked_add(1).ok_or_else(corrupt)?;
    Ok(OutputPage {
        items,
        next,
        more: indexed_more(Some(next), total),
    })
}

/// None is a result-size refusal, never missing history or an empty response.
// formal: core — Charge the complete payload and require progress for every continuing page. | replay_rules::indexed_advance
pub(in crate::responses) async fn complete(
    source: &mut AgentOutputObservation<'_>,
    origin: &crate::agent_page::AgentPageOrigin,
    reading: AgentResponseReading,
) -> Result<Option<V2ResponseObject>, AgentReadError> {
    let mut response = project_metadata(source, origin, reading).await?;
    if source.metadata().index.is_none() {
        return Ok(Some(response));
    }
    let mut bytes = serde_json::to_vec(&response).map_err(|_| corrupt())?.len();
    let mut from = 0;
    loop {
        let page = output_change_page(source, from).await?;
        for item in page.items {
            let size = serde_json::to_vec(&item).map_err(|_| corrupt())?.len();
            let Some(total) =
                indexed_bytes(bytes, size, OUTPUT_PAGE_BYTES).map_err(|()| corrupt())?
            else {
                return Ok(None);
            };
            bytes = total;
            response.output.push(item);
        }
        let Some(next) = indexed_advance(from, page.next, page.more).map_err(|()| corrupt())?
        else {
            break;
        };
        from = next;
    }
    Ok(Some(response))
}

/// Find the first immutable change that contains an output event at `offset`.
/// Each probe is an indexed point, never an OFFSET or a prefix traversal.
// formal: core — Reject an offset beyond the certified output count. | replay_rules::indexed_seek
pub(in crate::responses) async fn seek(
    source: &mut AgentOutputObservation<'_>,
    offset: u64,
) -> Result<u64, AgentReadError> {
    let index = source.metadata().index.as_ref().ok_or_else(corrupt)?;
    let includes_tools = source.includes_tool_output();
    if !indexed_seek(offset, event_count(&index.totals, includes_tools)?) {
        return Err(AgentReadError::InvalidPage);
    }
    seek_change(source, 0, offset, |row| {
        event_count(&row.after, includes_tools)
    })
    .await
}

// formal: core — Require the sought message ordinal and an advanced count. | replay_rules::message_seek
pub(in crate::responses) async fn seek_message(
    source: &mut AgentOutputObservation<'_>,
    message: u64,
) -> Result<AgentOutputChange, AgentReadError> {
    let position = seek_change(source, 0, message, |row| Ok(row.after.messages)).await?;
    source
        .changes(position, 1)
        .await?
        .into_iter()
        .next()
        .filter(|change| message_seek(message, change.message_ordinal, change.after.messages))
        .ok_or_else(corrupt)
}

// formal: core — Probe the half-open interval and retain the correct side of each certified point. | replay_rules::indexed_probe
async fn seek_change(
    source: &mut AgentOutputObservation<'_>,
    mut low: u64,
    offset: u64,
    count: impl Fn(&AgentOutputChange) -> Result<u64, AgentReadError>,
) -> Result<u64, AgentReadError> {
    let mut high = source
        .metadata()
        .index
        .as_ref()
        .ok_or_else(corrupt)?
        .changes;
    while let Some(mid) = indexed_midpoint(low, high) {
        let rows = source.changes(mid, 1).await?;
        let row = rows.first().ok_or_else(corrupt)?;
        (low, high) = indexed_probe(low, high, mid, offset, count(row)?).ok_or_else(corrupt)?;
    }
    Ok(low)
}
