use super::rules::{
    point_requested, point_source, points_complete, retain_point, retained_bytes, PointRetention,
    PointSource, AUDIT_BYTES, COMMAND_BYTES,
};
use super::*;
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::{
    log_store::log_database,
    reads::{certified::visit_range, LogRange},
    source_keys,
};
use crate::retained_agent_reads::audit_tail_encoding;
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry};
use std::collections::{BTreeMap, BTreeSet};

pub enum AuditTail {
    Pending(BTreeSet<u64>),
    Verified(BTreeMap<u64, AgentLogEntry>),
    OverBudget,
}

impl AuditTail {
    // formal: no decision — Keep the distinct requested rows of the active segment.
    pub fn new(requested: impl Iterator<Item = u64>) -> Self {
        Self::Pending(requested.collect())
    }
}

/// Internal to one settlement call: no captured handle escapes the borrowed
/// transaction. Authenticate selected closed points and visit the active tail
/// once, retaining only the fixed set of original command facts.
// formal: no decision — Read one command's points without a shared tail.
pub async fn read<A: Sync, P: ReadPort, const N: usize>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    requested: [Option<u64>; N],
    session: &mut ClientSession,
) -> Result<BTreeMap<u64, AgentLogEntry>> {
    read_points(store, head, requested, None, session).await
}

// formal: no decision — Read one command's points and share the active tail of this audit.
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

// formal: core — Share verified active rows and fall back above the budget. An encoding error refuses the audit. | MongoDB driver and JSON size | Apply the exact encoding result before updating the shared cache. | retained_agent_reads::audit_tail_encoding
async fn read_audit_tail<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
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
            source_keys::require_index_cached::<P>(
                &log_database(store),
                store.source_key_index,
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
                    if let Some(total) = audit_entry_bytes(&entry, bytes)? {
                        bytes = total;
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

// formal: core — Use the observed encoding size or return the original encoder error. | JSON encoder | The caller drops its cache above the budget. | retained_agent_reads::audit_tail_encoding
fn audit_entry_bytes(
    entry: &impl serde::Serialize,
    retained: usize,
) -> std::result::Result<Option<usize>, SandboxStoreError> {
    audit_tail_encoding(
        retained,
        serde_json::to_vec(entry).map(|encoded| encoded.len()),
        AUDIT_BYTES,
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

#[cfg(test)]
mod encoding_tests {
    use super::*;

    struct UnencodableEntry;

    impl serde::Serialize for UnencodableEntry {
        fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("unencodable retained entry"))
        }
    }

    #[test]
    fn malformed_audit_entry_refuses_instead_of_discarding_the_verified_cache() {
        assert!(matches!(
            audit_entry_bytes(&UnencodableEntry, 0),
            Err(SandboxStoreError::Corrupt(detail)) if detail == "unencodable retained entry"
        ));
        assert_eq!(audit_entry_bytes(&"entry", AUDIT_BYTES).unwrap(), None);
        assert_eq!(audit_entry_bytes(&"entry", 0).unwrap(), Some(7));
    }
}
