//! Certified compatibility event pages, bounded independently of lifetime size.
use super::{
    is_capacity_refusal,
    rules::{page_row, PageRow},
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::{
    agent_log_reader_rules::{
        authorized_end, permits_compatibility_page, sealed_prefix, shorter_point_window,
    },
    agent_log_reads::{
        integrity, read_bounded,
        rules::{window_source, WindowSource},
        snapshot_session, transaction_error,
    },
    agent_log_segments::{
        capture::{self, CaptureMode, CapturedLog},
        projection,
        reads::{
            certified::{verify_terminal_seal, visit_range},
            LogRange,
        },
        Head,
    },
    agent_log_storage::legacy_proof::read::check_creation,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::ClientSession;

const MAX_BYTES: usize = 4 * 1024 * 1024;
const POINT_ROWS: u16 = 32;

// formal: core — Return only the authorized prefix of one captured log. | JSON serialization and MongoDB driver | Refuse an invalid page before the snapshot, leave an unproved legacy log to the caller, and end the page before the row that does not fit. | agent_log_segment_reads::rules::page_row
pub async fn read<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    after: u64,
    limit: u16,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    if !permits_compatibility_page(limit) {
        return Err(SandboxStoreError::InvalidPage);
    }
    let mut session = snapshot_session(store).await?;
    let (head, current) = integrity::read_head(store, &agent.id, &mut session, Some(agent), true)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    // The snapshot may include later appends. Return only the authorized prefix.
    let end = authorized_end(after, agent.conversation.last_seq, limit);
    let segmented = match window_source(head.segmented.as_ref(), head.prefix_proved) {
        WindowSource::Segmented(segmented) => segmented,
        WindowSource::Unproved => return Ok(None),
        WindowSource::Proved => {
            let from = after.min(end);
            return read_bounded(
                store,
                &agent.id,
                from,
                end,
                &head,
                &mut session,
                usize::MAX,
                true,
            )
            .await;
        }
    };
    let range = LogRange {
        after,
        through: end,
        limit,
    };
    if let Some(page) = sealed_page(store, &current, segmented, range, &mut session).await? {
        return Ok(Some(page));
    }
    let source = capture::capture(store, &current, &mut session, CaptureMode::Snapshot)
        .await
        .map_err(transaction_error)?;
    let mut page = EventPage::new();
    let mut cursor = after;
    while cursor < end {
        let through = authorized_end(cursor, end, POINT_ROWS);
        for entry in points(store, &source, &mut session, cursor, through).await? {
            cursor = entry.seq;
            if !page.push(entry)? {
                return Ok(Some(page.entries));
            }
        }
    }
    Ok(Some(page.entries))
}

/// One event page and the bytes of its encoded array.
#[doc(hidden)]
pub struct EventPage {
    pub entries: Vec<AgentLogEntry>,
    bytes: usize,
}

impl Default for EventPage {
    // formal: no decision — Start an empty page.
    fn default() -> Self {
        Self::new()
    }
}

impl EventPage {
    // formal: no decision — Start with the two bytes of an empty array.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            bytes: 2,
        }
    }

    // formal: core — Add the row, end the page before it, or refuse a single row that is too large. | JSON serialization | Return false when the page is full. | agent_log_segment_reads::rules::page_row
    pub fn push(&mut self, entry: AgentLogEntry) -> Result<bool, SandboxStoreError> {
        let size = serde_json::to_vec(&entry)
            .map_err(|_| SandboxStoreError::Corrupt("invalid Agent event".into()))?
            .len();
        match page_row(self.entries.len(), self.bytes, size, MAX_BYTES) {
            PageRow::Exceeded => Err(SandboxStoreError::AgentLogCapacityExceeded),
            PageRow::Full => Ok(false),
            PageRow::Keep(bytes) => {
                self.bytes = bytes;
                self.entries.push(entry);
                Ok(true)
            }
        }
    }
}

/// A sealed page can verify its original rows against immutable leaf digests
/// without materializing unrelated active history. Keep semantic projection
/// and head validation in the same source snapshot.
// formal: core — Read a page that ends before the active rows without capturing them. | MongoDB driver | Verify the terminal seal and the projection first, and check the lineage of every row after the page is full. | agent_log_reader_rules::sealed_prefix
async fn sealed_page<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    head: &Head,
    range: LogRange,
    session: &mut ClientSession,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    if !sealed_prefix(range.after, range.through, head.active_start_seq as u64) {
        return Ok(None);
    }
    verify_terminal_seal(store, head, session)
        .await
        .map_err(transaction_error)?;
    projection::stored::read(store, agent, head, session)
        .await
        .map_err(transaction_error)?;
    let mut page = EventPage::new();
    let mut open = true;
    visit_range(store, head, range, session, true, |entry| {
        check_creation(agent, &entry)?;
        if open {
            open = page.push(entry)?;
        }
        Ok(())
    })
    .await
    .map_err(transaction_error)?;
    Ok(Some(page.entries))
}

/// A requested row count is an upper bound. Halving a 32-row page needs at
/// most five retries, retains at most 4 MiB, and keeps every retry in the same
/// certified snapshot. The caller advances only past admitted source rows.
// formal: core — Retry a window that is too large with half its rows in the same snapshot. | MongoDB driver | Any other refusal ends the read. | agent_log_reader_rules::shorter_point_window
pub(super) async fn points<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &CapturedLog<TransactionIdentity>,
    session: &mut ClientSession,
    after: u64,
    mut through: u64,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    loop {
        match capture::points(
            store,
            source,
            &(after + 1..=through).collect::<Vec<_>>(),
            session,
            CaptureMode::Snapshot,
        )
        .await
        .map_err(transaction_error)
        {
            Err(error) if is_capacity_refusal(&error) => {
                let Some(end) = shorter_point_window(after, through) else {
                    return Err(error);
                };
                through = end;
            }
            result => return result,
        }
    }
}
