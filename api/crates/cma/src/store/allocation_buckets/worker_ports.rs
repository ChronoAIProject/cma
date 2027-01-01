//! Connect allocation maintenance to the existing application store ports.
use super::{
    publication::BucketTransaction, unavailable, Lane, ReportingStore, Result, SandboxUsage,
};
use cma_usage::allocation_bucket_worker_store::{self as worker, AllocationBucketWorkerPorts};
use mongodb::bson::Document;

#[cfg(test)]
pub(super) use cma_usage::{
    allocation_bucket_lease_rules::PAGE_SIZE, allocation_bucket_publication_store::Progress,
};

impl AllocationBucketWorkerPorts for BucketTransaction<'_> {
    // formal: blocked — Read the original clock and application circuit on Usage's worker_start path. | disabled_maintenance_and_initialization_create_no_bucket_or_control_records
    fn check_circuit(&self) -> Result<()> {
        self.0.check_circuit(super::super::usage_reports::now())
    }

    // formal: blocked — Decode the original MongoDB BSON state on the worker_page path and preserve its unavailable result. | multi_replica_backfill_resumes_pages_and_reuses_unchanged_history
    fn read_state(&self, document: &Document) -> Result<SandboxUsage> {
        super::super::sandbox_usage::read_state(document).map_err(unavailable)
    }
}

impl ReportingStore {
    // formal: blocked — Bind the MongoDB ledger and application circuit ports to Usage's worker_start decision. | large_pages_shrink_to_transaction_budget_without_skipping_members
    pub(crate) async fn maintain_allocation_buckets(
        &self,
        enabled: bool,
        lane: Lane,
    ) -> Result<worker::Maintenance> {
        worker::maintain_allocation_buckets(
            &self.allocation_ledger_source(),
            &BucketTransaction(self),
            enabled,
            lane,
        )
        .await
    }
}
