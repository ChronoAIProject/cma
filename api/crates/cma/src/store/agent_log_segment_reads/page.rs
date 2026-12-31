//! Certified compatibility event pages, bounded independently of lifetime size.
use super::*;
use crate::store::agent_log_reads::{integrity, read_bounded};
use cma_core_store::agent_log_reader_rules::{
    authorized_end, permits_compatibility_page, sealed_prefix, shorter_point_window,
};
use segments::capture;

const MAX_BYTES: usize = 4 * 1024 * 1024;

pub(in crate::store) async fn read(
    store: &MongoSandboxStore,
    agent: &Agent,
    after: u64,
    limit: u16,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    if !permits_compatibility_page(limit) {
        return Err(SandboxStoreError::InvalidPage);
    }
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let (head, current) = integrity::read_head(store, &agent.id, &mut session, Some(agent))
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    // The snapshot may include later appends. Return only the authorized prefix.
    let end = authorized_end(after, agent.conversation.last_seq, limit);
    let Some(segmented) = &head.segmented else {
        if !head.trusted {
            return Ok(None);
        }
        return read_bounded(
            store,
            &agent.id,
            after.min(end),
            end,
            &head,
            &mut session,
            usize::MAX,
        )
        .await;
    };
    let range = LogRange {
        after,
        through: end,
        limit,
    };
    if let Some(page) = sealed_page(store, &current, segmented, range, &mut session).await? {
        return Ok(Some(page));
    }
    let source = capture::capture(
        store,
        &current,
        &mut session,
        capture::CaptureMode::Snapshot,
    )
    .await
    .map_err(segment_error)?;
    let mut entries = Vec::new();
    let mut bytes = 2;
    let mut cursor = after;
    while cursor < end {
        let page = points(store, &source, &mut session, cursor, end.min(cursor + 32)).await?;
        for entry in page {
            let size = serde_json::to_vec(&entry)
                .map_err(|_| SandboxStoreError::Corrupt("invalid Agent event".into()))?
                .len()
                + usize::from(!entries.is_empty());
            if bytes + size > MAX_BYTES {
                if entries.is_empty() {
                    return Err(SandboxStoreError::AgentLogCapacityExceeded);
                }
                return Ok(Some(entries));
            }
            bytes += size;
            cursor = entry.seq;
            entries.push(entry);
        }
    }
    Ok(Some(entries))
}

/// A sealed page can verify its original rows against immutable leaf digests
/// without materializing unrelated active history. Keep semantic projection
/// and head validation in the same source snapshot.
async fn sealed_page(
    store: &MongoSandboxStore,
    agent: &Agent,
    head: &segments::Head,
    range: LogRange,
    session: &mut ClientSession,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    if !sealed_prefix(range.after, range.through, head.active_start_seq as u64) {
        return Ok(None);
    }
    segments::verify_terminal_seal(store, head, session)
        .await
        .map_err(segment_error)?;
    segments::projection::read(store, agent, head, session)
        .await
        .map_err(segment_error)?;
    let mut entries = Vec::new();
    let mut bytes = 2;
    let mut full = false;
    segments::visit_range(store, head, range, session, true, |entry| {
        validate_lineage(agent, &entry)?;
        if full {
            return Ok(());
        }
        let size = serde_json::to_vec(&entry)
            .map_err(|_| SandboxStoreError::Corrupt("invalid Agent event".into()))?
            .len()
            + usize::from(!entries.is_empty());
        if bytes + size > MAX_BYTES {
            if entries.is_empty() {
                return Err(SandboxStoreError::AgentLogCapacityExceeded);
            }
            full = true;
        } else {
            bytes += size;
            entries.push(entry);
        }
        Ok(())
    })
    .await
    .map_err(segment_error)?;
    Ok(Some(entries))
}

/// A requested row count is an upper bound. Halving a 32-row page needs at
/// most five retries, retains at most 4 MiB, and keeps every retry in the same
/// certified snapshot. The caller advances only past admitted source rows.
pub(super) async fn points(
    store: &MongoSandboxStore,
    source: &capture::CapturedLog,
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
            capture::CaptureMode::Snapshot,
        )
        .await
        .map_err(segment_error)
        {
            Err(SandboxStoreError::AgentLogCapacityExceeded) => {
                let Some(end) = shorter_point_window(after, through) else {
                    return Err(SandboxStoreError::AgentLogCapacityExceeded);
                };
                through = end;
            }
            result => return result,
        }
    }
}
