//! Public projection over certified source points, never a reconstructed log.
use super::*;
use crate::replay_rules::{indexed_event_count, IndexedReplayCounts};
use crate::responses::v2::{output::OutputProjection, V2OutputItem};
use layer2_core::sandbox::agent_output_index::{
    AgentOutputChange, AgentOutputTotals, AgentToolOutputState,
};
use layer2_core::sandbox::store::indexed::OUTPUT_PAGE_BYTES;
use layer2_core::sandbox::{AgentOutputObservation, AgentReadError};

mod metadata;
mod output;

#[track_caller]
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

pub(in crate::responses) async fn output_page(
    source: &mut AgentOutputObservation<'_>,
    from: u64,
) -> Result<OutputPage, AgentReadError> {
    if source.includes_tool_output() {
        return output_change_page(source, from).await;
    }

    let index = source.metadata().index.as_ref().ok_or_else(corrupt)?;
    let total = index.changes;
    let messages = message_items(&index.totals);
    let Some(first) = source.changes(from, 1).await?.pop() else {
        return Ok(terminal_page(total));
    };
    let message = message_items(&first.before);
    let row = if message_items(&first.after) > message {
        first
    } else {
        if let Some(tool) = &first.tool {
            output::validate_tool_change(source, &first, tool).await?;
        } else {
            change_events(source, &first).await?;
        }
        if message == messages {
            return Ok(terminal_page(total));
        }
        let position = seek_change(source, from + 1, message, |row| {
            Ok(message_items(&row.after))
        })
        .await?;
        source
            .changes(position, 1)
            .await?
            .pop()
            .ok_or_else(corrupt)?
    };
    if row.message_ordinal != Some(message) || message_items(&row.after) != message + 1 {
        return Err(corrupt());
    }
    Ok(OutputPage {
        items: vec![bounded_item(source, &row).await?],
        next: row.ordinal + 1,
        more: message_items(&row.after) < messages,
    })
}

fn message_items(totals: &AgentOutputTotals) -> u64 {
    totals.messages + u64::from(totals.text.is_open())
}

fn terminal_page(next: u64) -> OutputPage {
    OutputPage {
        items: Vec::new(),
        next,
        more: false,
    }
}

async fn bounded_item(
    source: &mut AgentOutputObservation<'_>,
    change: &AgentOutputChange,
) -> Result<V2OutputItem, AgentReadError> {
    let item = current_item(source, change).await?;
    let size = serde_json::to_vec(&item).map_err(|_| corrupt())?.len();
    if size + 2048 > OUTPUT_PAGE_BYTES {
        return Err(AgentReadError::Unavailable(
            "one output item exceeds the page budget".into(),
        ));
    }
    Ok(item)
}

async fn output_change_page(
    source: &mut AgentOutputObservation<'_>,
    from: u64,
) -> Result<OutputPage, AgentReadError> {
    let index = source.metadata().index.as_ref().ok_or_else(corrupt)?;
    let total = index.changes;
    let includes_tools = source.includes_tool_output();
    let seek_next_item = includes_tools && index.totals.text.deltas > 0;
    let Some(mut change) = source.changes(from, 1).await?.pop() else {
        return Ok(terminal_page(total));
    };
    if seek_next_item && change.after.items == change.before.items {
        let position = seek_change(source, from + 1, change.after.items, |row| {
            Ok(row.after.items)
        })
        .await?;
        let Some(next) = source.changes(position, 1).await?.pop() else {
            return Ok(terminal_page(total));
        };
        change = next;
    }
    let mut items = Vec::new();
    if let Some(tool) = change.tool.as_ref().filter(|_| !includes_tools) {
        output::validate_tool_change(source, &change, tool).await?;
    } else if change.after.items > change.before.items {
        items.push(bounded_item(source, &change).await?);
    } else if !includes_tools {
        change_events(source, &change).await?;
    }
    let next = change.ordinal + 1;
    Ok(OutputPage {
        items,
        next,
        more: next < total,
    })
}

/// None is a result-size refusal, never missing history or an empty response.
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
            bytes = bytes
                .checked_add(serde_json::to_vec(&item).map_err(|_| corrupt())?.len() + 1)
                .ok_or_else(corrupt)?;
            if bytes > OUTPUT_PAGE_BYTES {
                return Ok(None);
            }
            response.output.push(item);
        }
        if !page.more {
            break;
        }
        if page.next <= from {
            return Err(corrupt());
        }
        from = page.next;
    }
    Ok(Some(response))
}

/// Find the first immutable change that contains an output event at `offset`.
/// Each probe is an indexed point, never an OFFSET or a prefix traversal.
pub(in crate::responses) async fn seek(
    source: &mut AgentOutputObservation<'_>,
    offset: u64,
) -> Result<u64, AgentReadError> {
    let index = source.metadata().index.as_ref().ok_or_else(corrupt)?;
    let includes_tools = source.includes_tool_output();
    if offset > event_count(&index.totals, includes_tools)? {
        return Err(AgentReadError::InvalidPage);
    }
    seek_change(source, 0, offset, |row| {
        event_count(&row.after, includes_tools)
    })
    .await
}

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
        .filter(|change| change.message_ordinal == Some(message) && change.after.messages > message)
        .ok_or_else(corrupt)
}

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
    while low < high {
        let mid = low + (high - low) / 2;
        let rows = source.changes(mid, 1).await?;
        let row = rows.first().ok_or_else(corrupt)?;
        if count(row)? <= offset {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    Ok(low)
}
