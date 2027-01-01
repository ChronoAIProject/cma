use crate::{
    home_export_job_shape::{export_shapes_match, ExportShapeField},
    home_export_transfer_policy::{
        export_archive_source_ready, export_lifecycle_tag, ExportArchiveIdentity, ExportLifecycle,
    },
    home_snapshot_job_transfer::{
        upload_snapshot_archive, ExportArchiveAcknowledgement, ExportArchiveUpload,
        ExportPodReference, ExportTransferErrors,
    },
};

use cma_sandbox_contract::hosted::checkpoint_store::{CheckpointArchiveStore, CheckpointArchiveUpload};
use crate::{
    AdapterError, HomeSnapshotExportJobObservation, HomeSnapshotExportJobRequest,
    HomeSnapshotExportJobStore, HomeSnapshotExportReceipt, Result,
};

use super::{invalid, PersistentHomeVolumes, Phase};

// formal: blocked — Supply the exact retained Pod name and UID and the existing transfer operations. | Sandbox Adapter upload_snapshot_archive and CheckpointArchiveStore | Keep the original typed request and storage port throughout the attempt. | provider::home_volumes_api::snapshot_jobs::transfer::tests::full_upload_checks_receipt_stream_remote_success_and_original_pod
pub(super) async fn upload(
    store: &PersistentHomeVolumes,
    request: &HomeSnapshotExportJobRequest,
    ready: &HomeSnapshotExportJobObservation,
    archive_store: &dyn CheckpointArchiveStore,
) -> Result<HomeSnapshotExportReceipt> {
    upload_snapshot_archive(
        store.provider.export_pods(),
        ExportPodReference {
            name: &ready.receipt.pod_reference,
            uid: &ready.receipt.pod_generation,
        },
        || verify_ready(store, request, ready),
        |bytes| decode_receipt(request, bytes),
        archive_identity,
        |upload| store_archive(archive_store, upload),
        ExportTransferErrors {
            invalid,
            unavailable,
        },
    )
    .await
}

// formal: blocked — Re-observe a ready bound source and compare the original observations. | Sandbox Adapter export_archive_source_ready and Kubernetes exporter observation | Keep readiness and bound-volume refusal ahead of provider reads. | provider::home_volumes_api::snapshot_jobs::transfer::tests::unready_or_unbound_export_refuses_before_reading_provider
async fn verify_ready(
    store: &PersistentHomeVolumes,
    request: &HomeSnapshotExportJobRequest,
    ready: &HomeSnapshotExportJobObservation,
) -> Result<()> {
    if !export_archive_source_ready(export_lifecycle_tag(export_phase(ready.phase)), ready.view.bound_volume.as_deref()) {
        return Err(invalid());
    }
    let observed = store.observe_export_job(request, ready).await?;
    if !export_shapes_match(&observation_fields(&observed), &observation_fields(ready)) {
        return Err(invalid());
    }
    Ok(())
}

// formal: blocked — Decode the original receipt and pass it to the typed request validator. | Serde and HomeSnapshotExportReceipt::validate_for | Preserve the original refusal before archive upload. | provider::home_volumes_api::snapshot_jobs::transfer::tests::mismatched_or_oversized_receipt_cannot_start_an_archive_upload
fn decode_receipt(
    request: &HomeSnapshotExportJobRequest,
    bytes: &[u8],
) -> Result<HomeSnapshotExportReceipt> {
    let receipt: HomeSnapshotExportReceipt =
        serde_json::from_slice(bytes).map_err(|_| invalid())?;
    receipt.validate_for(&request.export)?;
    Ok(receipt)
}

// formal: no decision — Borrow the exact checked object name, digest and byte count.
fn archive_identity(receipt: &HomeSnapshotExportReceipt) -> ExportArchiveIdentity<'_> {
    ExportArchiveIdentity {
        object_reference: &receipt.checkpoint.object_reference,
        sha256: &receipt.checkpoint.sha256,
        size_bytes: receipt.archive_bytes,
    }
}

// formal: no decision — Forward the original channel and borrow the existing storage port.
async fn store_archive(
    archive_store: &dyn CheckpointArchiveStore,
    upload: ExportArchiveUpload<AdapterError>,
) -> Result<ExportArchiveAcknowledgement> {
    let response = archive_store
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

// formal: no decision — Return the original transport-unavailable result.
fn unavailable() -> AdapterError {
    AdapterError::Unavailable("snapshot export file transfer did not complete".into())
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
        Number(i64::from(export_lifecycle_tag(export_phase(*phase)))),
    ]
}

// formal: blocked — Keep every observed Contract phase. | Sandbox Contract HomeSnapshotExportJobPhase | Carry each foreign phase to the corresponding Adapter lifecycle variant. | provider::home_volumes_api::snapshot_jobs::transfer::raw_contract_export_phases_keep_lifecycle_and_tag
pub(super) fn export_phase(phase: Phase) -> ExportLifecycle {
    match phase {
        Phase::Pending => ExportLifecycle::Pending,
        Phase::Exporting => ExportLifecycle::Exporting,
        Phase::Ready => ExportLifecycle::Ready,
        Phase::Failed => ExportLifecycle::Failed,
    }
}

#[cfg(test)]
#[test]
fn raw_contract_export_phases_keep_lifecycle_and_tag() {
    for (phase, tag) in [
        (Phase::Pending, 0),
        (Phase::Exporting, 1),
        (Phase::Ready, 2),
        (Phase::Failed, 3),
    ] {
        assert_eq!(export_lifecycle_tag(export_phase(phase)), tag);
    }
}

#[cfg(test)]
#[path = "home_snapshot_job_transfer_tests.rs"]
mod tests;
