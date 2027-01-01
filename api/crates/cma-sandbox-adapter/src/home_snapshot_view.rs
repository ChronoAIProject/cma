//! A distinct disk restored from the exact snapshot admitted for offline export.

use cma_sandbox_contract::home_snapshot_view as contract;

use crate::{HomeSnapshotExportRequest, Result};

pub use contract::{HomeSnapshotViewObservation, HomeSnapshotViewReceipt};
pub type HomeSnapshotViewInventoryEntry =
    contract::HomeSnapshotViewInventoryEntry<HomeSnapshotExportRequest>;

#[async_trait::async_trait]
pub trait HomeSnapshotViewStore: Send + Sync {
    async fn view_inventory(&self) -> Result<Vec<HomeSnapshotViewInventoryEntry>>;
    /// Returns before binding. The exporter consumer can then be scheduled.
    async fn prepare_view(
        &self,
        request: &HomeSnapshotExportRequest,
    ) -> Result<HomeSnapshotViewObservation>;
    /// Never recreate a missing view; verify snapshot UID through first binding.
    async fn observe_view(
        &self,
        request: &HomeSnapshotExportRequest,
        previous: &HomeSnapshotViewObservation,
    ) -> Result<HomeSnapshotViewObservation>;
    async fn remove_view(
        &self,
        request: &HomeSnapshotExportRequest,
        receipt: Option<&HomeSnapshotViewReceipt>,
    ) -> Result<()>;
}
