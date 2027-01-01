use cma_runtime_wire::home_snapshot_export::{HomeSnapshotExportPolicy, HomeSnapshotExportRequest};
use crate::home_snapshot_view::{HomeSnapshotViewObservation, HomeSnapshotViewReceipt};

use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum HomeSnapshotExportJobPhase {
    Pending,
    Exporting,
    Ready,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotExportJobRequest<Request> {
    pub export: HomeSnapshotExportRequest<Request>,
    pub view: HomeSnapshotViewReceipt,
    /// Allocate durably before scheduling; only cleanup may retire an attempt.
    pub attempt: u64,
    pub image: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotExportJobReceipt {
    pub request_sha256: String,
    pub pod_reference: String,
    pub pod_generation: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSnapshotExportJobObservation {
    pub receipt: HomeSnapshotExportJobReceipt,
    pub view: HomeSnapshotViewObservation,
    pub phase: HomeSnapshotExportJobPhase,
}

/// Provider checks over the retained export, restored view and actual job identity.
pub trait HomeSnapshotJobPolicy: HomeSnapshotExportPolicy {
    fn validate_view(
        receipt: &HomeSnapshotViewReceipt,
        request: &HomeSnapshotExportRequest<Self>,
    ) -> Result<(), Self::Error>;

    fn validate_job(request: &HomeSnapshotExportJobRequest<Self>) -> Result<(), Self::Error>;
    fn validate_job_image(image: &str) -> Result<(), Self::Error>;
    fn job_digest(request: &HomeSnapshotExportJobRequest<Self>) -> Result<String, Self::Error>;

    fn validate_job_receipt(
        receipt: &HomeSnapshotExportJobReceipt,
        request: &HomeSnapshotExportJobRequest<Self>,
    ) -> Result<(), Self::Error>;
}

impl<Request: HomeSnapshotJobPolicy> HomeSnapshotExportJobRequest<Request> {
    // formal: no decision — Forward the entire retained job and its original export.
    pub fn validate(&self) -> Result<(), Request::Error> {
        Request::validate_job(self)
    }

    // formal: no decision — Forward the exact image string to the provider grammar.
    pub fn validate_image(image: &str) -> Result<(), Request::Error> {
        Request::validate_job_image(image)
    }

    // formal: no decision — Forward each retained field to the provider digest.
    pub fn computed_sha256(&self) -> Result<String, Request::Error> {
        Request::job_digest(self)
    }
}

impl HomeSnapshotExportJobReceipt {
    // formal: no decision — Forward retained job and Pod observations with the original request.
    pub fn validate_for<Request: HomeSnapshotJobPolicy>(
        &self,
        request: &HomeSnapshotExportJobRequest<Request>,
    ) -> Result<(), Request::Error> {
        Request::validate_job_receipt(self, request)
    }
}
