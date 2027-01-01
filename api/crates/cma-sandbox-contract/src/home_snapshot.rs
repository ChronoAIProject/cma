//! Validate the exact retained Wire snapshot request and its provider receipt.

use cma_runtime_wire::{
    home_volume::identifier,
    runtime_failure::WireValueError,
};
use sha2::{Digest, Sha256};

pub use cma_runtime_wire::home_snapshot::{
    HomeSnapshotObservation, HomeSnapshotPolicy, HomeSnapshotReceipt, HomeSnapshotRequest,
};

pub mod checks;

// formal: core — Validate the original retained Home before checking the exact capture coordinates. | home_snapshot::checks::check_capture
pub fn validate_snapshot<Request>(
    request: &HomeSnapshotRequest<Request>,
) -> Result<(), Request::Error>
where
    Request: HomeSnapshotPolicy,
    Request::Error: From<WireValueError>,
{
    request.home.receipt.validate_for(&request.home.request)?;
    if !checks::check_capture(request.epoch, &request.capture_id, &request.snapshot_class, identifier, identifier) {
        return Err(invalid().into());
    }
    Ok(())
}

// formal: no decision — Hash the original capture and retained Home coordinates in their fixed order.
pub fn snapshot_digest<Request>(request: &HomeSnapshotRequest<Request>) -> String {
    let mut digest = Sha256::new();
    digest.update(b"cma-home-snapshot-v1\0");
    for value in [
        request.capture_id.as_str(),
        &request.home.request.computed_sha256(),
        &request.home.receipt.volume_id,
        &request.home.receipt.request_sha256,
        &request.home.receipt.storage_reference,
        &request.home.receipt.storage_generation,
        &request.snapshot_class,
    ] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    digest.update(request.epoch.to_be_bytes());
    format!("{:x}", digest.finalize())
}

// formal: core — Keep the first request refusal before checking the exact capture identifier and storage receipt. | home_snapshot::checks::check_receipt
pub fn validate_snapshot_receipt<Request>(
    receipt: &HomeSnapshotReceipt,
    request: &HomeSnapshotRequest<Request>,
) -> Result<(), Request::Error>
where
    Request: HomeSnapshotPolicy,
    Request::Error: From<WireValueError>,
{
    request.validate()?;
    if !checks::check_receipt(
        &receipt.capture_id,
        &request.capture_id,
        || receipt.request_sha256 == request.computed_sha256(),
        &receipt.snapshot_reference,
        &receipt.snapshot_generation,
        identifier,
        identifier,
    ) {
        return Err(invalid().into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeSnapshotInventoryEntry<A> {
    pub request: HomeSnapshotRequest<A>,
    pub receipt: HomeSnapshotReceipt,
}

// formal: no decision — Construct the original snapshot authority refusal.
fn invalid() -> WireValueError {
    WireValueError::Rejected("home snapshot authority does not match its capture".into())
}
