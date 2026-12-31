//! Typed observations recorded for one immutable Home capture.
use crate::home_volume::{HomeVolumeAttachment, HomeVolumeAuthority};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Persist before allocation. A retry must retain this exact capture boundary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotRequest<Request> {
    pub capture_id: String,
    pub epoch: u64,
    pub home: HomeVolumeAttachment<Request>,
    pub snapshot_class: String,
}

/// Storage identity returned at allocation, even before the background copy completes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotReceipt {
    pub capture_id: String,
    pub request_sha256: String,
    pub snapshot_reference: String,
    pub snapshot_generation: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotObservation {
    pub receipt: HomeSnapshotReceipt,
    /// Provider capture time can precede completion of the background copy.
    pub captured_at: Option<String>,
    pub ready: bool,
}

/// Provider-owned checks on the retained allocation and its storage receipt.
pub trait HomeSnapshotPolicy: HomeVolumeAuthority {
    fn validate_snapshot(request: &HomeSnapshotRequest<Self>) -> Result<(), Self::Error>;
    fn snapshot_digest(request: &HomeSnapshotRequest<Self>) -> String;
    fn validate_snapshot_receipt(
        receipt: &HomeSnapshotReceipt,
        request: &HomeSnapshotRequest<Self>,
    ) -> Result<(), Self::Error>;
}

impl<Request: HomeSnapshotPolicy> HomeSnapshotRequest<Request> {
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
    pub fn validate_for<Request: HomeSnapshotPolicy>(
        &self,
        request: &HomeSnapshotRequest<Request>,
    ) -> Result<(), Request::Error> {
        Request::validate_snapshot_receipt(self, request)
    }
}
