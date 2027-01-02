//! Recorded authority for one offline export attempt and its streamed publication.

use cma_sandbox_contract::home_snapshot_authority::{
    snapshot_attempt, snapshot_destination, snapshot_encoded, snapshot_image, SnapshotDestination,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    AdapterError, HomeSnapshotExportReceipt, HomeSnapshotExportRequest,
    HomeSnapshotViewObservation, HomeSnapshotViewReceipt, Result,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportJobRequest {
    pub export: HomeSnapshotExportRequest,
    pub view: HomeSnapshotViewReceipt,
    /// Allocate durably before scheduling; only cleanup may retire an attempt.
    pub attempt: u64,
    pub image: String,
}

impl HomeSnapshotExportJobRequest {
    // formal: no decision — Validate the original view, then apply cma_sandbox_contract::home_snapshot_authority::snapshot_attempt before validate_image.
    pub fn validate(&self) -> Result<()> {
        self.view.validate_for(&self.export)?;
        if !snapshot_attempt(self.attempt) {
            return Err(invalid());
        }
        Self::validate_image(&self.image)
    }

    // formal: no decision — Validate the original complete image reference through cma_sandbox_contract::home_snapshot_authority::snapshot_image.
    pub fn validate_image(image: &str) -> Result<()> {
        if !snapshot_image(image.as_bytes()) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: no decision — Hash the complete encoding after the original view, attempt and image are admitted through cma_sandbox_contract::home_snapshot_authority::snapshot_encoded.
    pub fn computed_sha256(&self) -> Result<String> {
        self.validate()?;
        let mut hash = Sha256::new();
        hash.update(b"cma-home-export-job-v1\0");
        hash.update(snapshot_encoded(serde_json::to_vec(self)).ok_or_else(invalid)?);
        Ok(format!("{:x}", hash.finalize()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportJobReceipt {
    pub request_sha256: String,
    pub pod_reference: String,
    pub pod_generation: String,
}

impl HomeSnapshotExportJobReceipt {
    // formal: no decision — Keep the digest ahead of the exact Pod name and generation through cma_sandbox_contract::home_snapshot_authority::snapshot_destination.
    pub fn validate_for(&self, request: &HomeSnapshotExportJobRequest) -> Result<()> {
        let computed = request.computed_sha256()?;
        if !snapshot_destination(
            SnapshotDestination::ExportPod,
            &self.request_sha256,
            &computed,
            &self.pod_reference,
            &self.pod_generation,
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}

pub use cma_sandbox_contract::home_snapshot_job::HomeSnapshotExportJobPhase;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportJobObservation {
    pub receipt: HomeSnapshotExportJobReceipt,
    pub view: HomeSnapshotViewObservation,
    pub phase: HomeSnapshotExportJobPhase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeSnapshotExportJobInventoryEntry {
    pub request: HomeSnapshotExportJobRequest,
    pub receipt: HomeSnapshotExportJobReceipt,
}

#[async_trait::async_trait]
pub trait HomeSnapshotExportJobStore: Send + Sync {
    async fn export_job_inventory(&self) -> Result<Vec<HomeSnapshotExportJobInventoryEntry>>;
    async fn prepare_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
    ) -> Result<HomeSnapshotExportJobObservation>;
    async fn observe_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
        previous: &HomeSnapshotExportJobObservation,
    ) -> Result<HomeSnapshotExportJobObservation>;
    /// Verify the exact Pod, bounded receipt, complete bytes and upload identity.
    async fn upload_export(
        &self,
        request: &HomeSnapshotExportJobRequest,
        ready: &HomeSnapshotExportJobObservation,
        store: &dyn crate::hosted::CheckpointArchiveStore,
    ) -> Result<HomeSnapshotExportReceipt>;
    async fn remove_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
        receipt: Option<&HomeSnapshotExportJobReceipt>,
    ) -> Result<()>;
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("snapshot export job authority is inconsistent".into())
}
