use super::super::{ordinary, visit_range, LogRange};
use super::*;
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry};
use std::collections::{BTreeMap, BTreeSet};

const COMMAND_BYTES: usize = 4 * 1024 * 1024;
const AUDIT_BYTES: usize = 8 * 1024 * 1024;

pub(super) enum AuditTail {
    Pending(BTreeSet<u64>),
    Verified(BTreeMap<u64, AgentLogEntry>),
    OverBudget,
}

impl AuditTail {
    pub(super) fn new(requested: impl Iterator<Item = u64>) -> Self {
        Self::Pending(requested.collect())
    }
}

/// Internal to one settlement call: no captured handle escapes the borrowed
/// transaction. Authenticate selected closed points and visit the active tail
/// once, retaining only the fixed set of original command facts.
pub(super) async fn read<const N: usize>(
    store: &MongoSandboxStore,
    head: &Head,
    requested: [Option<u64>; N],
    session: &mut ClientSession,
) -> Result<BTreeMap<u64, AgentLogEntry>> {
    read_points(store, head, requested, None, session).await
}

pub(super) async fn read_with_tail<const N: usize>(
    store: &MongoSandboxStore,
    head: &Head,
    requested: [Option<u64>; N],
    tail: &mut AuditTail,
    session: &mut ClientSession,
) -> Result<BTreeMap<u64, AgentLogEntry>> {
    read_points(store, head, requested, Some(tail), session).await
}

async fn read_points<const N: usize>(
    store: &MongoSandboxStore,
    head: &Head,
    requested: [Option<u64>; N],
    tail: Option<&mut AuditTail>,
    session: &mut ClientSession,
) -> Result<BTreeMap<u64, AgentLogEntry>> {
    let requested: BTreeSet<_> = requested.into_iter().flatten().collect();
    if requested
        .iter()
        .any(|seq| *seq == 0 || *seq > head.last_seq as u64)
    {
        return Err(corrupt().into());
    }
    let mut rows = BTreeMap::new();
    let mut retained_bytes = 0;
    let mut retain = |entry: AgentLogEntry| {
        if requested.contains(&entry.seq) {
            retained_bytes += serde_json::to_vec(&entry).map_err(|_| corrupt())?.len();
            if retained_bytes > COMMAND_BYTES {
                return Err(SandboxStoreError::Unavailable(
                    "command source points exceed the bounded evidence budget".into(),
                ));
            }
            if rows.insert(entry.seq, entry).is_some() {
                return Err(corrupt());
            }
        }
        Ok(())
    };
    for sequence in requested
        .iter()
        .copied()
        .filter(|seq| *seq < head.active_start_seq as u64)
    {
        retain(ordinary::point(store, head, sequence, session).await?)?;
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
    if rows.len() != requested.len() {
        return Err(corrupt().into());
    }
    Ok(rows)
}

async fn read_audit_tail(
    store: &MongoSandboxStore,
    head: &Head,
    range: LogRange,
    requested: &BTreeSet<u64>,
    session: &mut ClientSession,
    tail: &mut AuditTail,
    retain: &mut (impl FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send),
) -> Result<()> {
    match tail {
        AuditTail::Verified(rows) => {
            // The catalog is read outside the data snapshot. Keep checking
            // the index even when all selected rows came from the snapshot.
            super::super::source_keys::require_index(
                &store.client.database(&store.agent_log.namespace().db),
                None,
            )
            .await?;
            for seq in requested.range((head.active_start_seq as u64)..) {
                retain(rows.get(seq).ok_or_else(corrupt)?.clone())?;
            }
            Ok(())
        }
        AuditTail::OverBudget => visit_range(store, head, range, session, false, retain).await,
        AuditTail::Pending(selected) => {
            let mut shared = Some(BTreeMap::new());
            let mut bytes = 0;
            visit_range(store, head, range, session, false, |entry| {
                if requested.contains(&entry.seq) {
                    retain(entry.clone())?;
                }
                if let Some(rows) = shared.as_mut().filter(|_| selected.contains(&entry.seq)) {
                    if let Ok(encoded) = serde_json::to_vec(&entry) {
                        bytes += encoded.len();
                    } else {
                        shared = None;
                        return Ok(());
                    }
                    if bytes <= AUDIT_BYTES {
                        rows.insert(entry.seq, entry);
                    } else {
                        shared = None;
                    }
                }
                Ok(())
            })
            .await?;
            // Publish only after the entire range passes its original proof.
            *tail = shared.map_or(AuditTail::OverBudget, AuditTail::Verified);
            Ok(())
        }
    }
}
