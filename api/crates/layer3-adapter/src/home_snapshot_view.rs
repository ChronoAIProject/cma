//! A distinct disk restored from the exact snapshot admitted for offline export.

use cma_sandbox_contract::home_snapshot_authority::{snapshot_destination, SnapshotDestination};
use serde::{Deserialize, Serialize};

use crate::{AdapterError, HomeSnapshotExportRequest, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotViewReceipt {
    pub request_sha256: String,
    pub volume_reference: String,
    pub volume_generation: String,
}

impl HomeSnapshotViewReceipt {
    // formal: no decision — Keep the exact digest, derived view name and original live Home through cma_sandbox_contract::home_snapshot_authority::snapshot_destination.
    pub fn validate_for(&self, request: &HomeSnapshotExportRequest) -> Result<()> {
        let computed = request.computed_sha256()?;
        if !snapshot_destination(
            SnapshotDestination::SnapshotView {
                source_volume: &request.snapshot.home.receipt.storage_reference,
            },
            &self.request_sha256,
            &computed,
            &self.volume_reference,
            &self.volume_generation,
        ) {
            return Err(AdapterError::Rejected(
                "snapshot export view does not match its source authority".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotViewObservation {
    pub receipt: HomeSnapshotViewReceipt,
    /// None while waiting for a consumer or the storage controller. Once verified,
    /// this exact backing volume may be observed without retaining the snapshot.
    pub bound_volume: Option<String>,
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
