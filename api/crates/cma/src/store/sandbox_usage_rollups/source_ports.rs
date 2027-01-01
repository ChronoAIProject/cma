//! Bind the Usage allocation reader to the application's collection and circuit.
use super::{unavailable, Range, ReportingStore, Result};
use crate::store::{sandbox_mongo::DOCUMENT_SCHEMA_VERSION, sandbox_usage::EVENTS};
use cma_usage::allocation_rollup_source::AllocationLedgerSource;
use layer2_core::{sandbox::store::SandboxStoreError, sandbox_usage::UsageEvent};
use mongodb::ClientSession;
use std::collections::BTreeMap;

pub(crate) use cma_usage::allocation_rollup_source::AllocationDelta;

impl ReportingStore {
    // formal: no decision — Borrow the same persistence, collection, schema and error renderer.
    fn allocation_ledger_source(&self) -> AllocationLedgerSource<'_> {
        AllocationLedgerSource {
            store: self,
            collection_name: EVENTS,
            schema_version: DOCUMENT_SCHEMA_VERSION,
            decode_unavailable: |error| unavailable(SandboxStoreError::Corrupt(error.to_string())),
        }
    }

    #[cfg(test)]
    // formal: blocked — Borrow the original MongoDB session for the Usage allocation_read_admission rule. | allocation_interval_native_cursor_matches_projection_with_and_without_index
    pub(crate) async fn allocation_events(
        &self,
        session: &mut ClientSession,
        ids: &[&str],
        range: Range,
    ) -> Result<BTreeMap<String, Vec<UsageEvent>>> {
        self.allocation_ledger_source()
            .allocation_events(session, ids, range)
            .await
    }

    // formal: blocked — Borrow the original MongoDB session for the Usage allocation_read_admission rule. | allocation_midnight_preserves_present_and_missing_revision_in_raw_cold_and_warm_reads
    pub(crate) async fn allocation_slice_events(
        &self,
        session: &mut ClientSession,
        ids: &[&str],
        range: Range,
    ) -> Result<BTreeMap<String, Vec<UsageEvent>>> {
        self.allocation_ledger_source()
            .allocation_slice_events(session, ids, range)
            .await
    }

    // formal: blocked — Borrow the original MongoDB session for the Usage allocation_revision_bounds rule. | allocation_interval_native_boundaries_delta_and_snapshot_remain_exact
    pub(crate) async fn allocation_events_after(
        &self,
        session: &mut ClientSession,
        deltas: &[AllocationDelta<'_>],
        range: Range,
    ) -> Result<BTreeMap<String, Vec<UsageEvent>>> {
        self.allocation_ledger_source()
            .allocation_events_after(session, deltas, range)
            .await
    }

    // formal: blocked — Keep the original MongoDB session and start the application timer when Usage allocation_read_admission reaches a cold read. | allocation_cold_range_native_snapshot_and_late_corruption_are_not_declines
    pub(super) async fn allocation_range_events(
        &self,
        session: &mut ClientSession,
        ids: &[&str],
        range: Range,
    ) -> Result<Option<BTreeMap<String, Vec<UsageEvent>>>> {
        self.allocation_ledger_source()
            .allocation_range_events(session, ids, range, || {
                self.time_read("allocation_cold_range_raw")
            })
            .await
    }
}
