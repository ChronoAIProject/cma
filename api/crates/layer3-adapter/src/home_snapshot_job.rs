//! Recorded authority for one offline export attempt and its streamed publication.

use sha2::{Digest, Sha256};

use crate::agent_sandbox::NativePoolClaimRequest;
use crate::{
    AdapterError, HomeSnapshotExportReceipt, HomeSnapshotExportRequest, HomeSnapshotViewObservation,
    HomeSnapshotViewReceipt, Result,
};
use cma_sandbox_contract::home_snapshot_job::HomeSnapshotJobPolicy;

pub use cma_sandbox_contract::home_snapshot_job::{
    HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt,
};

pub type HomeSnapshotExportJobRequest =
    cma_sandbox_contract::home_snapshot_job::HomeSnapshotExportJobRequest<NativePoolClaimRequest>;

impl HomeSnapshotJobPolicy for NativePoolClaimRequest {
    fn validate_view(
        receipt: &HomeSnapshotViewReceipt,
        request: &HomeSnapshotExportRequest,
    ) -> Result<()> {
        crate::home_snapshot_view::validate_snapshot_view(receipt, request)
    }

    fn validate_job(request: &HomeSnapshotExportJobRequest) -> Result<()> {
        request.view.validate_for(&request.export)?;
        if request.attempt == 0 {
            return Err(invalid());
        }
        Self::validate_job_image(&request.image)
    }

    fn validate_job_image(image: &str) -> Result<()> {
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

    fn job_digest(request: &HomeSnapshotExportJobRequest) -> Result<String> {
        request.validate()?;
        let mut hash = Sha256::new();
        hash.update(b"cma-home-export-job-v1\0");
        hash.update(serde_json::to_vec(request).map_err(|_| invalid())?);
        Ok(format!("{:x}", hash.finalize()))
    }

    fn validate_job_receipt(
        receipt: &HomeSnapshotExportJobReceipt,
        request: &HomeSnapshotExportJobRequest,
    ) -> Result<()> {
        if receipt.request_sha256 != request.computed_sha256()?
            || receipt.pod_reference != format!("cma-export-{}", &receipt.request_sha256[..48])
            || receipt.pod_generation.is_empty()
            || receipt.pod_generation.len() > 253
            || receipt.pod_generation.trim() != receipt.pod_generation
            || receipt.pod_generation.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        Ok(())
    }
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
