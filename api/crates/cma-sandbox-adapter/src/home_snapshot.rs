//! Storage snapshots name one immutable view of an exact persistent home.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AdapterError, HomeVolumeAttachment, Result};

pub(crate) mod digest;
pub(crate) mod validation;
use digest::{append_snapshot_digest, SnapshotDigestFields};
use validation::{snapshot_capture_header_valid, snapshot_receipt_matches, SnapshotReceiptFields};

/// Persist before allocation. Retrying this request must not move the capture boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotRequest {
    pub capture_id: String,
    pub epoch: u64,
    pub home: HomeVolumeAttachment,
    pub snapshot_class: String,
}

impl HomeSnapshotRequest {
    // formal: open — Check native Home authority before applying the proved snapshot capture header. | home_snapshot::validation::snapshot_capture_header_valid
    pub fn validate(&self) -> Result<()> {
        self.home.receipt.validate_for(&self.home.request)?;
        if !snapshot_capture_header_valid(self.epoch, &self.capture_id, &self.snapshot_class) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: blocked — Hash the exact ordered snapshot request and receipt fields. | SHA-256 and nested Home request digest | home_snapshot::digest::append_snapshot_digest
    pub fn computed_sha256(&self) -> String {
        let home_request_sha256 = self.home.request.computed_sha256();
        let mut digest = Sha256::new();
        append_snapshot_digest(
            &mut digest,
            SnapshotDigestFields {
                capture_id: &self.capture_id,
                home_request_sha256: &home_request_sha256,
                volume_id: &self.home.receipt.volume_id,
                receipt_request_sha256: &self.home.receipt.request_sha256,
                storage_reference: &self.home.receipt.storage_reference,
                storage_generation: &self.home.receipt.storage_generation,
                snapshot_class: &self.snapshot_class,
            },
            self.epoch,
        );
        format!("{:x}", digest.finalize())
    }
}

/// Record immediately after allocation, including when the background copy is pending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotReceipt {
    pub capture_id: String,
    pub request_sha256: String,
    pub snapshot_reference: String,
    pub snapshot_generation: String,
}

impl HomeSnapshotReceipt {
    // formal: open — Validate the native source request before applying the proved snapshot receipt identity and storage checks. | home_snapshot::validation::snapshot_receipt_matches
    pub fn validate_for(&self, request: &HomeSnapshotRequest) -> Result<()> {
        request.validate()?;
        if !snapshot_receipt_matches(
            SnapshotReceiptFields {
                capture_id: &self.capture_id,
                request_digest: &self.request_sha256,
                reference: &self.snapshot_reference,
                generation: &self.snapshot_generation,
            },
            &request.capture_id,
            &request.computed_sha256(),
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotObservation {
    pub receipt: HomeSnapshotReceipt,
    /// Provider capture time can precede completion of the background copy.
    pub captured_at: Option<String>,
    pub ready: bool,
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

fn invalid() -> AdapterError {
    AdapterError::Rejected("home snapshot authority does not match its capture".into())
}
