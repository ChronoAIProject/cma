//! Persisted authority for an offline Home export job.

use cma_runtime_wire::{home_volume::identifier, runtime_failure::WireValueError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::home_snapshot_view::{HomeSnapshotViewObservation, HomeSnapshotViewReceipt, HomeSnapshotViewSource};

pub mod checks;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeSnapshotExportJobRequest<Export> {
    pub export: Export,
    pub view: HomeSnapshotViewReceipt,
    /// Allocate durably before scheduling; only cleanup may retire an attempt.
    pub attempt: u64,
    pub image: String,
}

impl<Export: HomeSnapshotViewSource> HomeSnapshotExportJobRequest<Export> {
    // formal: core — Validate the original view, then pass the attempt and image to the checked authority rule. | home_snapshot_job::checks::job_request_authorized
    pub fn validate(&self) -> Result<(), Export::Error> {
        self.view.validate_for(&self.export)?;
        validate_job_authority(self.attempt, &self.image)
    }

    // formal: core — Parse the original digest separator with a fixed valid attempt for the standalone image check. | home_snapshot_job::checks::job_request_authorized
    pub fn validate_image(image: &str) -> Result<(), Export::Error> {
        validate_job_authority(1, image)
    }

    // formal: core — Validate before hashing the same serialized job fields with the original domain prefix. | home_snapshot_job::checks::job_request_authorized
    pub fn computed_sha256(&self) -> Result<String, Export::Error>
    where
        Export: Serialize,
    {
        self.validate()?;
        let mut hash = Sha256::new();
        hash.update(b"cma-home-export-job-v1\0");
        hash.update(serde_json::to_vec(self).map_err(|_| invalid())?);
        Ok(format!("{:x}", hash.finalize()))
    }
}

// formal: core — Pass both fields obtained at the first original digest separator, with the admitted attempt. | home_snapshot_job::checks::job_request_authorized
fn validate_job_authority<E: From<WireValueError>>(attempt: u64, image: &str) -> Result<(), E> {
    let parts = image
        .split_once("@sha256:")
        .map(|(repository, digest)| (repository.as_bytes(), digest.as_bytes()));
    if checks::job_request_authorized(attempt, parts) {
        Ok(())
    } else {
        Err(invalid().into())
    }
}

// formal: no decision — Construct the original job authority refusal.
fn invalid() -> WireValueError {
    WireValueError::Rejected("snapshot export job authority is inconsistent".into())
}

impl<Export: HomeSnapshotViewSource + Serialize> HomeSnapshotJobReceiptSource
    for HomeSnapshotExportJobRequest<Export>
{
    type Error = Export::Error;

    // formal: no decision — Return the original validated job digest or its original error.
    fn job_digest(&self) -> Result<String, Self::Error> {
        self.computed_sha256()
    }
}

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
