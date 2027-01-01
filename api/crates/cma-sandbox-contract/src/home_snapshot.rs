//! Storage snapshots name one immutable view of an exact persistent home.

use cma_runtime_wire::{home_volume::identifier, runtime_failure::WireValueError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::home_volume::{HomeVolumeAttachment, NativeHomeReceiptAuthority};

pub mod checks;

/// Persist before allocation. Retrying this request must not move the capture boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotRequest<A> {
    pub capture_id: String,
    pub epoch: u64,
    pub home: HomeVolumeAttachment<A>,
    pub snapshot_class: String,
}

impl<A: NativeHomeReceiptAuthority> HomeSnapshotRequest<A> {
    // formal: core — Validate the original Home receipt before checking its capture coordinates. | Home receipt validation | Preserve the original receipt refusal and check the supplied epoch, capture ID and class. | home_snapshot::checks::check_capture
    pub fn validate(&self) -> Result<(), A::Error> {
        self.home.receipt.validate_for(&self.home.request)?;
        if !checks::check_capture(
            self.epoch,
            &self.capture_id,
            &self.snapshot_class,
            identifier,
            identifier,
        ) {
            return Err(invalid().into());
        }
        Ok(())
    }
}

impl<A> HomeSnapshotRequest<A> {
    // formal: no decision — Hash the original capture and retained Home coordinates in their fixed order.
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(b"cma-home-snapshot-v1\0");
        for value in [
            self.capture_id.as_str(),
            &self.home.request.computed_sha256(),
            &self.home.receipt.volume_id,
            &self.home.receipt.request_sha256,
            &self.home.receipt.storage_reference,
            &self.home.receipt.storage_generation,
            &self.snapshot_class,
        ] {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
        digest.update(self.epoch.to_be_bytes());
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
    // formal: core — Validate the original snapshot request and its exact provider receipt. | Wire digest and identifiers | Preserve the original request refusal before comparing the capture, digest, reference and generation. | home_snapshot::checks::check_receipt
    pub fn validate_for<A: NativeHomeReceiptAuthority>(
        &self,
        request: &HomeSnapshotRequest<A>,
    ) -> Result<(), A::Error> {
        request.validate()?;
        if !checks::check_receipt(
            &self.capture_id,
            &request.capture_id,
            || self.request_sha256 == request.computed_sha256(),
            &self.snapshot_reference,
            &self.snapshot_generation,
            identifier,
            identifier,
        ) {
            return Err(invalid().into());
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
pub struct HomeSnapshotInventoryEntry<A> {
    pub request: HomeSnapshotRequest<A>,
    pub receipt: HomeSnapshotReceipt,
}

// formal: no decision — Return the original capture rejection detail.
fn invalid() -> WireValueError {
    WireValueError::Rejected("home snapshot authority does not match its capture".into())
}
