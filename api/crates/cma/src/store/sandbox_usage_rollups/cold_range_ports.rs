//! Bind the Usage cold-range reader to the existing reporting read timers.
use super::{Range, ReportingStore, Result, SandboxUsage};
use cma_usage::allocation_cold_range::Prepared;
use mongodb::ClientSession;

impl ReportingStore {
    // formal: blocked — Carry the actual MongoDB session and circuit timer to Usage cold_allocation_admission and its admitted read. | allocation_cold_range_native_snapshot_and_late_corruption_are_not_declines
    pub(crate) async fn cold_allocation_range(
        &self,
        session: &mut ClientSession,
        states: &[SandboxUsage],
        range: Range,
    ) -> Result<Option<Prepared>> {
        self.allocation_ledger_source()
            .cold_allocation_range(session, states, range, |label| self.time_read(label))
            .await
    }
}
