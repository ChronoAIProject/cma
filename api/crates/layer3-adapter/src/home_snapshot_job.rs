//! Recorded authority for one offline export attempt and its streamed publication.

use cma_sandbox_contract::home_snapshot_job as contract;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    AdapterError, HomeSnapshotExportReceipt, HomeSnapshotExportRequest, HomeSnapshotViewReceipt,
    Result,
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
    pub fn validate(&self) -> Result<()> {
        self.view.validate_for(&self.export)?;
        if self.attempt == 0 {
            return Err(invalid());
        }
        Self::validate_image(&self.image)
    }

    pub fn validate_image(image: &str) -> Result<()> {
        let (repository, digest) = image.split_once("@sha256:").ok_or_else(invalid)?;
        if repository.is_empty()
            || repository.len() > 512
            || !repository
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'/' | b'-' | b'_' | b':'))
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn computed_sha256(&self) -> Result<String> {
        self.validate()?;
        let mut hash = Sha256::new();
        hash.update(b"cma-home-export-job-v1\0");
        hash.update(serde_json::to_vec(self).map_err(|_| invalid())?);
        Ok(format!("{:x}", hash.finalize()))
    }
}

pub use contract::{
    HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt,
};
pub type HomeSnapshotExportJobInventoryEntry =
    contract::HomeSnapshotExportJobInventoryEntry<HomeSnapshotExportJobRequest>;

impl contract::HomeSnapshotJobReceiptSource for HomeSnapshotExportJobRequest {
    type Error = AdapterError;

    // formal: no decision — Forward the validated export job digest or its original error.
    fn job_digest(&self) -> Result<String> {
        self.computed_sha256()
    }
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
