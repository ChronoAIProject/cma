use cma_sandbox_adapter::{
    home_export_job_shape::{export_shapes_match, ExportShapeField},
    home_export_transfer_policy::{export_archive_source_ready, ExportArchiveIdentity},
    home_snapshot_job_transfer::{
        upload_snapshot_archive, ExportArchiveAcknowledgement, ExportArchivePort,
        ExportArchiveUpload, ExportPodReference,
    },
};

use crate::hosted::{CheckpointArchiveStore, CheckpointArchiveUpload};
use crate::{
    AdapterError, HomeSnapshotExportJobObservation, HomeSnapshotExportJobRequest,
    HomeSnapshotExportJobStore, HomeSnapshotExportReceipt, Result,
};

use super::{invalid, PersistentHomeVolumes, Phase};

struct ArchivePort<'a> {
    store: &'a PersistentHomeVolumes,
    request: &'a HomeSnapshotExportJobRequest,
    ready: &'a HomeSnapshotExportJobObservation,
    archive_store: &'a dyn CheckpointArchiveStore,
}

// formal: core — Keep the existing typed entry point and submit the exact observed Pod identity. | cma_sandbox_adapter::home_export_transfer_policy::export_archive_identity_matches
pub(super) async fn upload(
    store: &PersistentHomeVolumes,
    request: &HomeSnapshotExportJobRequest,
    ready: &HomeSnapshotExportJobObservation,
    archive_store: &dyn CheckpointArchiveStore,
) -> Result<HomeSnapshotExportReceipt> {
    upload_snapshot_archive(
        &store.export_pods,
        ExportPodReference {
            name: &ready.receipt.pod_reference,
            uid: &ready.receipt.pod_generation,
        },
        &ArchivePort {
            store,
            request,
            ready,
            archive_store,
        },
    )
    .await
}

#[async_trait::async_trait]
impl ExportArchivePort for ArchivePort<'_> {
    type Error = AdapterError;
    type Receipt = HomeSnapshotExportReceipt;

    // formal: core — Only re-observe a ready bound source and compare the entire returned observation. | cma_sandbox_adapter::home_export_transfer_policy::export_archive_source_ready
    async fn verify_ready(&self) -> Result<()> {
        if !export_archive_source_ready(
            phase_tag(self.ready.phase),
            self.ready.view.bound_volume.as_deref(),
        ) {
            return Err(invalid());
        }
        let observed = self
            .store
            .observe_export_job(self.request, self.ready)
            .await?;
        if !export_shapes_match(
            &observation_fields(&observed),
            &observation_fields(self.ready),
        ) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: core — Decode the original receipt and keep its typed request validation. | HomeSnapshotExportReceipt::validate_for
    fn decode_receipt(&self, bytes: &[u8]) -> Result<Self::Receipt> {
        let receipt: HomeSnapshotExportReceipt =
            serde_json::from_slice(bytes).map_err(|_| invalid())?;
        receipt.validate_for(&self.request.export)?;
        Ok(receipt)
    }

    // formal: no decision — Borrow the exact checked object name, digest and byte count.
    fn archive_identity<'a>(&self, receipt: &'a Self::Receipt) -> ExportArchiveIdentity<'a> {
        ExportArchiveIdentity {
            object_reference: &receipt.checkpoint.object_reference,
            sha256: &receipt.checkpoint.sha256,
            size_bytes: receipt.archive_bytes,
        }
    }

    // formal: no decision — Forward the original channel and borrow the existing storage port.
    async fn upload(
        &self,
        upload: ExportArchiveUpload<Self::Error>,
    ) -> Result<ExportArchiveAcknowledgement> {
        let response = self
            .archive_store
            .upload(CheckpointArchiveUpload {
                object_reference: upload.object_reference,
                sha256: upload.sha256,
                size_bytes: upload.size_bytes,
                chunks: upload.chunks,
            })
            .await?;
        Ok(ExportArchiveAcknowledgement {
            object_reference: response.object_reference,
            sha256: response.sha256,
            size_bytes: response.size_bytes,
        })
    }

    // formal: no decision — Return the original invalid-data result.
    fn invalid(&self) -> Self::Error {
        invalid()
    }

    // formal: no decision — Return the original transport-unavailable result.
    fn unavailable(&self) -> Self::Error {
        AdapterError::Unavailable("snapshot export file transfer did not complete".into())
    }
}

// formal: no decision — Project the exact observation phase variant.
fn phase_tag(phase: Phase) -> u8 {
    match phase {
        Phase::Pending => 0,
        Phase::Exporting => 1,
        Phase::Ready => 2,
        Phase::Failed => 3,
    }
}

// formal: no decision — Borrow all observed exporter identity, restore volume and phase fields.
fn observation_fields(observation: &HomeSnapshotExportJobObservation) -> [ExportShapeField<'_>; 9] {
    use crate::{
        HomeSnapshotExportJobReceipt, HomeSnapshotViewObservation, HomeSnapshotViewReceipt,
    };
    use ExportShapeField::{Number, Presence, Text};

    let HomeSnapshotExportJobObservation {
        receipt,
        view,
        phase,
    } = observation;
    let HomeSnapshotExportJobReceipt {
        request_sha256,
        pod_reference,
        pod_generation,
    } = receipt;
    let HomeSnapshotViewObservation {
        receipt: view,
        bound_volume,
    } = view;
    let HomeSnapshotViewReceipt {
        request_sha256: view_digest,
        volume_reference,
        volume_generation,
    } = view;
    [
        Text(request_sha256),
        Text(pod_reference),
        Text(pod_generation),
        Text(view_digest),
        Text(volume_reference),
        Text(volume_generation),
        Presence(bound_volume.is_some()),
        Text(bound_volume.as_deref().unwrap_or_default()),
        Number(i64::from(phase_tag(*phase))),
    ]
}

#[cfg(test)]
#[path = "home_snapshot_job_transfer_tests.rs"]
mod tests;
