//! Persisted authority for an offline Home export job.

use cma_runtime_wire::{home_volume::identifier, runtime_failure::WireValueError};
use serde::{Deserialize, Serialize};

use crate::home_snapshot_view::HomeSnapshotViewObservation;

pub mod checks;

/// Read the digest of the original validated export job.
pub trait HomeSnapshotJobReceiptSource {
    type Error: From<WireValueError>;

    fn job_digest(&self) -> Result<String, Self::Error>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeSnapshotExportJobPhase {
    Pending,
    Exporting,
    Ready,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportJobReceipt {
    pub request_sha256: String,
    pub pod_reference: String,
    pub pod_generation: String,
}

impl HomeSnapshotExportJobReceipt {
    // formal: core — Bind the Pod receipt to the actual validated export job. | Export job request and provider identity | Preserve the export job digest refusal before checking the original Pod reference and generation. | home_snapshot_job::checks::check_receipt
    pub fn validate_for<R: HomeSnapshotJobReceiptSource>(
        &self,
        request: &R,
    ) -> Result<(), R::Error> {
        let expected = request.job_digest()?;
        if !checks::check_receipt(
            &self.request_sha256,
            &expected,
            &self.pod_reference,
            &self.pod_generation,
            identifier,
        ) {
            return Err(WireValueError::Rejected(
                "snapshot export job authority is inconsistent".into(),
            )
            .into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportJobObservation {
    pub receipt: HomeSnapshotExportJobReceipt,
    pub view: HomeSnapshotViewObservation,
    pub phase: HomeSnapshotExportJobPhase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeSnapshotExportJobInventoryEntry<R> {
    pub request: R,
    pub receipt: HomeSnapshotExportJobReceipt,
}
