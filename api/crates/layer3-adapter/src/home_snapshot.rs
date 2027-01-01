//! Storage snapshots name one immutable view of an exact persistent home.

use cma_sandbox_contract::home_snapshot as contract;

use crate::{agent_sandbox::NativePoolClaimRequest, Result};

pub use contract::{HomeSnapshotObservation, HomeSnapshotReceipt};
pub type HomeSnapshotRequest = contract::HomeSnapshotRequest<NativePoolClaimRequest>;
pub type HomeSnapshotInventoryEntry = contract::HomeSnapshotInventoryEntry<NativePoolClaimRequest>;

/// Allocation and observation never stop runtime writers or wait for a full copy.
#[async_trait::async_trait]
pub trait HomeSnapshotStore: Send + Sync {
    async fn snapshot_inventory(&self) -> Result<Vec<HomeSnapshotInventoryEntry>>;
    async fn prepare_snapshot(
        &self,
        request: &HomeSnapshotRequest,
    ) -> Result<HomeSnapshotObservation>;
    /// A recorded snapshot disappearing is a failure, never a request to recapture.
    async fn observe_snapshot(
        &self,
        request: &HomeSnapshotRequest,
        previous: &HomeSnapshotObservation,
    ) -> Result<HomeSnapshotObservation>;
    async fn remove_snapshot(
        &self,
        request: &HomeSnapshotRequest,
        receipt: Option<&HomeSnapshotReceipt>,
    ) -> Result<()>;
}
