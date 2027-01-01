//! A distinct disk restored from the exact snapshot admitted for offline export.

use crate::{AdapterError, HomeSnapshotExportRequest, Result};

pub use cma_sandbox_contract::home_snapshot_view::{HomeSnapshotViewObservation, HomeSnapshotViewReceipt};

pub(crate) fn validate_snapshot_view(
    receipt: &HomeSnapshotViewReceipt,
    request: &HomeSnapshotExportRequest,
) -> Result<()> {
    if receipt.request_sha256 != request.computed_sha256()?
        || receipt.volume_reference != format!("cma-view-{}", &receipt.request_sha256[..52])
        || receipt.volume_reference == request.snapshot.home.receipt.storage_reference
        || receipt.volume_generation.is_empty()
        || receipt.volume_generation.len() > 253
        || receipt.volume_generation.trim() != receipt.volume_generation
        || receipt.volume_generation.chars().any(char::is_control)
    {
        return Err(AdapterError::Rejected(
            "snapshot export view does not match its source authority".into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeSnapshotViewInventoryEntry {
    pub request: HomeSnapshotExportRequest,
    pub receipt: HomeSnapshotViewReceipt,
}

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
