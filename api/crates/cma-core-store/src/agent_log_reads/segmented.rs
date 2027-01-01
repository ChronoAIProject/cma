//! Bound the compatibility vector; indexed consumers use their own page ports.
use super::{
    integrity::ReadHead,
    rules::{charge_row, compatibility_rows, CompatibilityRows},
    transaction_error,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::{
    reads::{certified::visit_range, LogRange},
    Head, MAX_ENTRIES,
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry};
use mongodb::ClientSession;

const MAX_BYTES: usize = 4 * 1024 * 1024;

/// This compatibility API returns every requested row or an explicit refusal.
/// Paging the underlying query cannot remove this vector's total memory bound.
/// Large-history response and transcript consumers must use their page ports.
// formal: core — Refuse a compatibility answer that cannot fit before its rows are read. | JSON serialization and MongoDB driver | Check the captured tail and seal also for an empty request, and charge the encoded rows in order. | agent_log_reads::rules::compatibility_rows
pub(super) async fn read_compatibility_window<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    head: &ReadHead,
    segmented: &Head,
    after: u64,
    through: u64,
    session: &mut ClientSession,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let limit = match compatibility_rows(after, through, MAX_ENTRIES as u64) {
        CompatibilityRows::Invalid => return Err(SandboxStoreError::InvalidPage),
        CompatibilityRows::Exceeded => return Err(SandboxStoreError::AgentLogCapacityExceeded),
        CompatibilityRows::Read(limit) => limit,
    };
    let mut entries = Vec::new();
    let mut bytes = 0_usize;
    // Even an empty request must check the captured tail/seal proof. In
    // particular, a future cursor cannot hide an uncommitted source append.
    visit_range(
        store,
        segmented,
        LogRange {
            after: after.min(head.last_seq),
            through: through.min(head.last_seq),
            limit,
        },
        session,
        true,
        |entry| {
            head.validate_lineage(&entry)?;
            let size = serde_json::to_vec(&entry)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                .len();
            bytes = charge_row(bytes, size, MAX_BYTES)
                .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
            entries.push(entry);
            Ok(())
        },
    )
    .await
    .map_err(transaction_error)?;
    Ok(entries)
}
