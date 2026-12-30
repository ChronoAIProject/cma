//! Storage snapshots name one immutable view of an exact persistent home.

use sha2::{Digest, Sha256};

use crate::agent_sandbox::NativePoolClaimRequest;
use crate::{AdapterError, Result};
use cma_runtime_wire::home_snapshot::HomeSnapshotAuthority;
pub use cma_runtime_wire::home_snapshot::{HomeSnapshotObservation, HomeSnapshotReceipt};
pub type HomeSnapshotRequest = cma_runtime_wire::home_snapshot::HomeSnapshotRequest<NativePoolClaimRequest>;

impl HomeSnapshotAuthority for NativePoolClaimRequest {
    fn validate_snapshot(snapshot: &HomeSnapshotRequest) -> Result<()> {
        snapshot.home.receipt.validate_for(&snapshot.home.request)?;
        if snapshot.epoch == 0 || !identifier(&snapshot.capture_id) || !identifier(&snapshot.snapshot_class) {
            return Err(invalid());
        }
        Ok(())
    }

    fn snapshot_digest(snapshot: &HomeSnapshotRequest) -> String {
        let mut digest = Sha256::new();
        digest.update(b"cma-home-snapshot-v1\0");
        for value in [
            snapshot.capture_id.as_str(),
            &snapshot.home.request.computed_sha256(),
            &snapshot.home.receipt.volume_id,
            &snapshot.home.receipt.request_sha256,
            &snapshot.home.receipt.storage_reference,
            &snapshot.home.receipt.storage_generation,
            &snapshot.snapshot_class,
        ] {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
        digest.update(snapshot.epoch.to_be_bytes());
        format!("{:x}", digest.finalize())
    }

    fn validate_snapshot_receipt(
        receipt: &HomeSnapshotReceipt,
        request: &HomeSnapshotRequest,
    ) -> Result<()> {
        request.validate()?;
        if receipt.capture_id != request.capture_id
            || receipt.request_sha256 != request.computed_sha256()
            || !identifier(&receipt.snapshot_reference)
            || !identifier(&receipt.snapshot_generation)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeSnapshotInventoryEntry {
    pub request: HomeSnapshotRequest,
    pub receipt: HomeSnapshotReceipt,
}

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

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("home snapshot authority does not match its capture".into())
}
