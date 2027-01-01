//! Bind Usage's allocation bucket reader to the application read circuit.
use super::{Range, ReportingStore, Result, SandboxUsage};
use cma_usage::allocation_cold_range::Prepared;
use mongodb::ClientSession;

impl ReportingStore {
    // formal: blocked — Pass the original MongoDB session and reporting circuit timer to Usage's bucket_read_admission rule. | disabled_bucket_reader_refuses_before_touching_corrupt_cache
    pub(crate) async fn bucketed_allocation_range(
        &self,
        session: &mut ClientSession,
        states: &[SandboxUsage],
        range: Range,
    ) -> Result<Prepared> {
        self.allocation_ledger_source()
            .bucketed_allocation_range(
                session,
                states,
                range,
                self.view_policy.allocation_rollups_enabled,
                |label| self.time_read(label),
                |members, seconds, docs, cache_us| {
                    #[cfg(test)]
                    eprintln!(
                        "bucket_cache_read members={members} seconds={seconds} docs={docs} cache_us={cache_us}",
                    );
                    let _ = (members, seconds, docs, cache_us);
                },
            )
            .await
    }
}
