use super::*;
use crate::replay_rules::{
    indexed_charge, indexed_kind, indexed_more, indexed_terminal, indexed_window, page_reaches,
    IndexedCharge, IndexedRead, IndexedStatus,
};
use crate::responses::v2::projection::indexed as projection;
use crate::responses::v2::V2ResponseStatus;
use layer2_core::sandbox::store::indexed::{OUTPUT_PAGE_BYTES, OUTPUT_PAGE_CHANGES};
use layer2_core::sandbox::{
    agent_io::AgentResponseReading, AgentOutputObservation, AgentReadError,
};
use serde_json::json;

pub(in crate::responses::v2) struct Page {
    pub events: Vec<Value>,
    pub through: u64,
    pub last: u64,
    pub more: bool,
    pub terminal: bool,
    pub pagination_required: bool,
}

// formal: core — Select the exact replay window and bound the visible page before releasing any terminal event. | replay_rules::indexed_window
pub(in crate::responses::v2) async fn read(
    source: &mut AgentOutputObservation<'_>,
    origin: &crate::agent_page::AgentPageOrigin,
    reading: AgentResponseReading,
    next: u64,
) -> Result<Page, AgentReadError> {
    let metadata = projection::project_metadata(source, origin, reading.clone()).await?;
    let index = source.metadata().index.as_ref();
    let count = index
        .map(|i| projection::event_count(&i.totals, source.includes_tool_output()))
        .transpose()?;
    let window =
        indexed_window(count, metadata.terminal(), next).ok_or(AgentReadError::InvalidPage)?;
    let last = window.last;
    let mut page = Page {
        events: vec![],
        through: source.metadata().through,
        last,
        more: false,
        terminal: false,
        pagination_required: false,
    };
    // Opening frames do not wait for source payloads or the terminal object.
    if let IndexedRead::Opening { count, more } = window.read {
        page.events = super::projection::events(&metadata, index.is_some())
            .into_iter()
            .take(count as usize)
            .filter(|v| page_reaches(next, v["sequence_number"].as_u64()))
            .collect();
        page.more = more;
        return Ok(page);
    }
    if let IndexedRead::Output(offset) = window.read {
        let from = projection::seek(source, offset).await?;
        let changes = source.changes(from, OUTPUT_PAGE_CHANGES).await?;
        let mut bytes = 0_usize;
        for change in changes {
            for event in projection::change_events(source, &change).await? {
                let seq = event["sequence_number"]
                    .as_u64()
                    .ok_or_else(projection::corrupt)?;
                if !page_reaches(next, Some(seq)) {
                    continue;
                }
                let size = serde_json::to_vec(&event)
                    .map_err(|_| projection::corrupt())?
                    .len();
                match indexed_charge(bytes, size, OUTPUT_PAGE_BYTES) {
                    IndexedCharge::TooLarge => {
                        page.pagination_required = true;
                        return Ok(page);
                    }
                    IndexedCharge::Next => {
                        page.more = true;
                        return Ok(page);
                    }
                    IndexedCharge::Include(total) => bytes = total,
                }
                page.events.push(event);
            }
        }
        page.more = indexed_more(
            page.events
                .last()
                .and_then(|v| v["sequence_number"].as_u64()),
            last,
        );
        return Ok(page);
    }
    if window.read == IndexedRead::Terminal {
        match projection::complete(source, origin, reading).await? {
            Some(response) => {
                let status = match response.status {
                    V2ResponseStatus::Queued => IndexedStatus::Queued,
                    V2ResponseStatus::InProgress => IndexedStatus::InProgress,
                    V2ResponseStatus::Completed => IndexedStatus::Completed,
                    V2ResponseStatus::Failed => IndexedStatus::Failed,
                    V2ResponseStatus::Incomplete => IndexedStatus::Incomplete,
                };
                let kind = indexed_kind(status);
                let event = json!({"type":kind,"sequence_number":last,"response":response});
                let size = serde_json::to_vec(&event)
                    .map_err(|_| projection::corrupt())?
                    .len();
                if !indexed_terminal(Some(size), OUTPUT_PAGE_BYTES) {
                    page.pagination_required = true;
                } else {
                    page.events.push(event);
                    page.terminal = true;
                }
            }
            None => page.pagination_required = true,
        }
    } else {
        page.terminal = window.read == IndexedRead::Finished;
    }
    Ok(page)
}
