use super::rules::{
    point_requested, point_source, points_complete, retain_point, retained_bytes, shared_tail,
    tail_read, PointRetention, PointSource, SharedTail, TailRead, AUDIT_BYTES, COMMAND_BYTES,
};
use super::*;
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::{
    log_store::log_database,
    reads::{certified::visit_range, LogRange},
    source_keys,
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry};
use std::collections::{BTreeMap, BTreeSet};

/// The active rows that the commands of one audit share.
pub type AuditTail = SharedTail<BTreeSet<u64>, BTreeMap<u64, AgentLogEntry>>;

impl AuditTail {
    // formal: no decision — Keep the distinct requested rows of the active segment.
    pub fn new(requested: impl Iterator<Item = u64>) -> Self {
        Self::Pending(requested.collect())
    }
}

/// Internal to one settlement call: no captured handle escapes the borrowed
/// transaction. Authenticate selected closed points and visit the active tail
/// once, retaining only the fixed set of original command facts.
// formal: core — Read one command's points without a shared tail. | agent_log_segments::command_evidence::rules::points_complete
pub async fn read<A: Sync, P: ReadPort, const N: usize>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    requested: [Option<u64>; N],
    session: &mut ClientSession,
) -> Result<BTreeMap<u64, AgentLogEntry>> {
    read_points(store, head, requested, None, session).await
}

// formal: core — Read one command's points and share the active tail of this audit. | agent_log_segments::command_evidence::rules::points_complete
pub async fn read_with_tail<A: Sync, P: ReadPort, const N: usize>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    requested: [Option<u64>; N],
    tail: &mut AuditTail,
    session: &mut ClientSession,
) -> Result<BTreeMap<u64, AgentLogEntry>> {
    read_points(store, head, requested, Some(tail), session).await
}

// formal: core — Read every requested original row once within the command's byte limit. | MongoDB driver and JSON size | Refuse a point outside the log before reading, prove sealed points one by one and visit the whole active range. | agent_log_segments::command_evidence::rules::points_complete
async fn read_points<A: Sync, P: ReadPort, const N: usize>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    requested: [Option<u64>; N],
    tail: Option<&mut AuditTail>,
    session: &mut ClientSession,
) -> Result<BTreeMap<u64, AgentLogEntry>> {
    let requested: BTreeSet<_> = requested.into_iter().flatten().collect();
    let positions: Vec<u64> = requested.iter().copied().collect();
    let mut sealed = Vec::new();
    for sequence in &requested {
        match point_source(*sequence, head.active_start_seq, head.last_seq) {
            PointSource::Refused => return Err(corrupt().into()),
            PointSource::Sealed => sealed.push(*sequence),
            PointSource::Active => {}
        }
    }
    let mut rows = BTreeMap::new();
    let mut retained = 0;
    let mut retain = |entry: AgentLogEntry| {
        if point_requested(&positions, entry.seq) {
            let size = serde_json::to_vec(&entry).map_err(|_| corrupt())?.len();
            let previous = rows.get(&entry.seq);
            retained = match retain_point(retained, size, COMMAND_BYTES, previous) {
                PointRetention::Keep(total) => total,
                PointRetention::OverBudget => {
                    return Err(SandboxStoreError::Unavailable(
                        "command source points exceed the bounded evidence budget".into(),
                    ))
                }
                PointRetention::Duplicate => return Err(corrupt()),
            };
            rows.insert(entry.seq, entry);
        }
        Ok(())
    };
    for sequence in sealed {
        retain(sealed_point(store, head, sequence, session).await?)?;
    }
    let range = LogRange {
        after: head.active_start_seq as u64 - 1,
        through: head.last_seq as u64,
        limit: u16::try_from(head.active_count).map_err(|_| corrupt())?,
    };
    match tail {
        Some(tail) => {
            read_audit_tail(store, head, range, &requested, session, tail, &mut retain).await?;
        }
        None => visit_range(store, head, range, session, false, &mut retain).await?,
    }
    let found: Vec<u64> = rows.keys().copied().collect();
    if !points_complete(&found, &positions) {
        return Err(corrupt().into());
    }
    Ok(rows)
}

// formal: core — Read exactly one proved row before the active segment. | MongoDB driver | Visit the range of this sequence alone and require its row. | agent_log_reader_rules::needs_active_proof
async fn sealed_point<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    sequence: u64,
    session: &mut ClientSession,
) -> Result<AgentLogEntry> {
    let mut found = None;
    let range = LogRange {
        after: sequence - 1,
        through: sequence,
        limit: 1,
    };
    visit_range(store, head, range, session, false, |entry| {
        found = Some(entry);
        Ok(())
    })
    .await?;
    found.ok_or_else(|| corrupt().into())
}

// formal: core — Share a selected row while the shared rows stay within the byte limit. | JSON size | A row above the limit drops every shared row. | agent_log_segments::command_evidence::rules::retained_bytes
fn share_row(
    shared: &mut Option<BTreeMap<u64, AgentLogEntry>>,
    bytes: &mut usize,
    entry: AgentLogEntry,
) {
    let Some(rows) = shared.as_mut() else {
        return;
    };
    let Ok(encoded) = serde_json::to_vec(&entry) else {
        *shared = None;
        return;
    };
    match retained_bytes(*bytes, encoded.len(), AUDIT_BYTES) {
        Some(total) => {
            *bytes = total;
            rows.insert(entry.seq, entry);
        }
        None => *shared = None,
    }
}

// formal: core — Share the selected active rows only after the whole range passed its proof. | MongoDB driver | Proved rows need a current index check first, and the first missing one is corrupt. A visited row goes to this command when it asked for it, and to the audit when the audit selected it. Also decided by agent_log_segments::command_evidence::rules::shared_tail, agent_log_segments::command_evidence::rules::point_source and agent_log_segments::command_evidence::rules::retained_bytes. | agent_log_segments::command_evidence::rules::tail_read
async fn read_audit_tail<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    range: LogRange,
    requested: &BTreeSet<u64>,
    session: &mut ClientSession,
    tail: &mut AuditTail,
    retain: &mut (impl FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send),
) -> Result<()> {
    match tail_read(tail) {
        TailRead::Reuse(rows) => {
            // The catalog is read outside the data snapshot. Keep checking
            // the index even when all selected rows came from the snapshot.
            source_keys::require_index_cached::<P>(
                &log_database(store),
                store.source_key_index,
                None,
            )
            .await?;
            for seq in requested {
                let source = point_source(*seq, head.active_start_seq, head.last_seq);
                if matches!(source, PointSource::Active) {
                    retain(rows.get(seq).ok_or_else(corrupt)?.clone())?;
                }
            }
            Ok(())
        }
        TailRead::Alone => visit_range(store, head, range, session, false, retain).await,
        TailRead::Collect(selected) => {
            let mut shared = Some(BTreeMap::new());
            let mut bytes = 0;
            let visited = visit_range(store, head, range, session, false, |entry| {
                if requested.contains(&entry.seq) {
                    retain(entry.clone())?;
                }
                if selected.contains(&entry.seq) {
                    share_row(&mut shared, &mut bytes, entry);
                }
                Ok(())
            })
            .await;
            *tail = shared_tail(visited, shared)?;
            Ok(())
        }
    }
}
