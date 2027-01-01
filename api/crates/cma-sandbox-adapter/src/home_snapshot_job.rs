//! Recorded authority for one offline export attempt and its streamed publication.

use cma_sandbox_contract::home_snapshot_job as contract;

use crate::{HomeSnapshotExportReceipt, HomeSnapshotExportRequest, Result};

pub use contract::{
    HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt,
};
pub type HomeSnapshotExportJobRequest =
    contract::HomeSnapshotExportJobRequest<HomeSnapshotExportRequest>;
pub type HomeSnapshotExportJobInventoryEntry =
    contract::HomeSnapshotExportJobInventoryEntry<HomeSnapshotExportJobRequest>;

#[async_trait::async_trait]
pub trait HomeSnapshotExportJobStore: Send + Sync {
    async fn export_job_inventory(&self) -> Result<Vec<HomeSnapshotExportJobInventoryEntry>>;
    async fn prepare_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
    ) -> Result<HomeSnapshotExportJobObservation>;
    async fn observe_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
        previous: &HomeSnapshotExportJobObservation,
    ) -> Result<HomeSnapshotExportJobObservation>;
    /// Verify the exact Pod, bounded receipt, complete bytes and upload identity.
    async fn upload_export(
        &self,
        request: &HomeSnapshotExportJobRequest,
        ready: &HomeSnapshotExportJobObservation,
        store: &dyn cma_sandbox_contract::hosted::checkpoint_store::CheckpointArchiveStore,
    ) -> Result<HomeSnapshotExportReceipt>;
    async fn remove_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
        receipt: Option<&HomeSnapshotExportJobReceipt>,
    ) -> Result<()>;
}
