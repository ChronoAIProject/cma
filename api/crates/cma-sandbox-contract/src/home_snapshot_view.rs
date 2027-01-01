//! Retained identity of the distinct disk restored for offline export.
use cma_runtime_wire::home_snapshot_export::HomeSnapshotExportRequest;
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::home_snapshot_job::HomeSnapshotJobPolicy;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotViewReceipt {
    pub request_sha256: String,
    pub volume_reference: String,
    pub volume_generation: String,
}

impl HomeSnapshotViewReceipt {
    // formal: no decision — Pass the complete receipt and typed export to the provider.
    pub fn validate_for<Request: HomeSnapshotJobPolicy>(
        &self,
        request: &HomeSnapshotExportRequest<Request>,
    ) -> Result<(), Request::Error> {
        Request::validate_view(self, request)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotViewObservation {
    pub receipt: HomeSnapshotViewReceipt,
    /// None while waiting for a consumer or the storage controller. Once verified,
    /// this exact backing volume may be observed without retaining the snapshot.
    pub bound_volume: Option<String>,
}
