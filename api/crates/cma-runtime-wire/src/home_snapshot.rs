//! Typed observations recorded for one immutable Home capture.
use crate::home_volume::{HomeVolumeAttachment, HomeVolumeAuthority};
use serde::{Deserialize, Serialize};

/// Persist before allocation. A retry must retain this exact capture boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotRequest<Request> {
    pub capture_id: String,
    pub epoch: u64,
    pub home: HomeVolumeAttachment<Request>,
    pub snapshot_class: String,
}

/// Storage identity returned at allocation, even before the background copy completes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotReceipt {
    pub capture_id: String,
    pub request_sha256: String,
    pub snapshot_reference: String,
    pub snapshot_generation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotObservation {
    pub receipt: HomeSnapshotReceipt,
    /// Provider capture time can precede completion of the background copy.
    pub captured_at: Option<String>,
    pub ready: bool,
}

/// Provider-owned checks on the retained allocation and its storage receipt.
pub trait HomeSnapshotAuthority: HomeVolumeAuthority {
    fn validate_snapshot(request: &HomeSnapshotRequest<Self>) -> Result<(), Self::Error>;
    fn snapshot_digest(request: &HomeSnapshotRequest<Self>) -> String;
    fn validate_snapshot_receipt(
        receipt: &HomeSnapshotReceipt,
        request: &HomeSnapshotRequest<Self>,
    ) -> Result<(), Self::Error>;
}

impl<Request: HomeSnapshotAuthority> HomeSnapshotRequest<Request> {
    // formal: no decision — Forward the same immutable allocation to its provider.
    pub fn validate(&self) -> Result<(), Request::Error> {
        Request::validate_snapshot(self)
    }

    // formal: no decision — Forward the original allocation with all stored fields.
    pub fn computed_sha256(&self) -> String {
        Request::snapshot_digest(self)
    }
}

impl HomeSnapshotReceipt {
    // formal: no decision — Forward the receipt and the exact allocation together.
    pub fn validate_for<Request: HomeSnapshotAuthority>(
        &self,
        request: &HomeSnapshotRequest<Request>,
    ) -> Result<(), Request::Error> {
        Request::validate_snapshot_receipt(self, request)
    }
}
