//! Bind Usage's allocation bucket reader to the application read circuit.
use super::{Range, ReportingStore, Result, SandboxUsage};
use cma_usage::{allocation_cold_range::Prepared, BucketReadMetric};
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
                |metric| match metric {
                    BucketReadMetric::Cache { members, seconds, docs, cache_us, elapsed } => {
                        metrics::histogram!("cma_usage_allocation_bucket_read_seconds", "phase" => "cache")
                            .record(elapsed.as_secs_f64());
                        #[cfg(test)]
                        eprintln!(
                            "bucket_cache_read members={members} seconds={seconds} docs={docs} cache_us={cache_us}",
                        );
                        let _ = (members, seconds, docs, cache_us);
                    }
                    BucketReadMetric::Delta(count) => {
                        metrics::counter!("cma_usage_allocation_bucket_reads_total", "outcome" => "delta")
                            .increment(count);
                    }
                    BucketReadMetric::Hit(count) => {
                        metrics::counter!("cma_usage_allocation_bucket_reads_total", "outcome" => "hit")
                            .increment(count);
                    }
                    BucketReadMetric::RawFallback(count) => {
                        metrics::counter!("cma_usage_allocation_bucket_reads_total", "outcome" => "raw_fallback")
                            .increment(count);
                    }
                },
            )
            .await
    }
}
