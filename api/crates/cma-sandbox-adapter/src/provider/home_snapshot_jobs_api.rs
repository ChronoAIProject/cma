use crate::{
    home_export_observation_policy::{
        export_observation_receipt_matches, export_observation_transition,
        export_observation_view_allowed, ExportObservationReceipt,
    },
    home_snapshot_jobs::{read_export_pod, schedule_export_pod, ExportScheduleError},
};
use k8s_openapi::api::core::v1::Pod;

use crate::{
    HomeSnapshotExportJobInventoryEntry, HomeSnapshotExportJobObservation,
    HomeSnapshotExportJobPhase as Phase, HomeSnapshotExportJobReceipt,
    HomeSnapshotExportJobRequest, HomeSnapshotExportJobStore, HomeSnapshotExportReceipt,
    HomeSnapshotViewObservation, HomeSnapshotViewStore, Result,
};

use super::{failure, PersistentHomeVolumes};

#[path = "home_snapshot_job_cleanup_api.rs"]
mod cleanup;
#[path = "home_snapshot_job_identity_api.rs"]
mod identity;
#[path = "home_snapshot_job_spec_api.rs"]
mod spec;
#[path = "home_snapshot_job_transfer_api.rs"]
mod transfer;

use spec::invalid;
use transfer::export_phase;

impl PersistentHomeVolumes {
    // formal: blocked — Read the exact deterministic exporter name. | Kubernetes and Sandbox Adapter read_export_pod | Keep the actual request-derived name and original read result. | provider::home_volumes_api::snapshot_jobs::tests::schedule_replays_one_pending_export_and_observes_ready_without_repeating_work
    async fn read_export_job(&self, request: &HomeSnapshotExportJobRequest) -> Result<Option<Pod>> {
        read_export_pod(self.provider.export_pods(), &spec::name(request)?)
            .await
            .map_err(|error| failure("read snapshot exporter", error))
    }

    // formal: blocked — Bind the live Pod to the original exporter request. | Kubernetes Pod and Sandbox Adapter validate_export_pod | Preserve exact retained receipt and manifest verification. | provider::home_volumes_api::snapshot_jobs::tests::exporter_observation_preserves_structural_policy_and_original_request_spelling
    fn export_job_receipt(
        &self,
        request: &HomeSnapshotExportJobRequest,
        pod: &Pod,
    ) -> Result<HomeSnapshotExportJobReceipt> {
        identity::receipt(self.provider.namespace(), self.provider.controller(), request, pod)
    }

    // formal: blocked — Preserve prior view identity before observing the provider. | Kubernetes view and Pod observation | Check the actual prior view receipt and the observed phase and bound volume. | provider::home_volumes_api::snapshot_jobs::tests::wrong_prior_view_refuses_before_reading_the_restored_volume
    async fn export_job_observation(
        &self,
        request: &HomeSnapshotExportJobRequest,
        receipt: HomeSnapshotExportJobReceipt,
        pod: &Pod,
        previous_view: &HomeSnapshotViewObservation,
    ) -> Result<HomeSnapshotExportJobObservation> {
        if !export_observation_receipt_matches(
            view_receipt_fields(&request.view),
            view_receipt_fields(&previous_view.receipt),
        ) {
            return Err(invalid());
        }
        let view = self.observe_view(&request.export, previous_view).await?;
        let phase = identity::phase(pod)?;
        if !export_observation_view_allowed(export_phase(phase), view.bound_volume.as_deref()) {
            return Err(invalid());
        }
        Ok(HomeSnapshotExportJobObservation {
            receipt,
            view,
            phase,
        })
    }
}

#[async_trait::async_trait]
impl HomeSnapshotExportJobStore for PersistentHomeVolumes {
    // formal: blocked — Forward the original exporter inventory request. | Kubernetes Pod list through cleanup::inventory | Retain the existing inventory identity and continuation checks. | provider::home_volumes_api::snapshot_jobs::tests::complete_job_inventory_includes_failed_and_deleting_attempts
    async fn export_job_inventory(&self) -> Result<Vec<HomeSnapshotExportJobInventoryEntry>> {
        cleanup::inventory(self).await
    }

    // formal: blocked — Preserve the observed view and original create/readback order. | Kubernetes Pod reads and Create through schedule_export_pod | Use the exact retained Pod name and preserve the original readback or Create error. | provider::home_volumes_api::snapshot_jobs::tests::failed_create_with_absent_readback_keeps_the_create_error
    async fn prepare_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
    ) -> Result<HomeSnapshotExportJobObservation> {
        let desired = spec::desired(self.provider.namespace(), self.provider.controller(), request)?;
        let view = self
            .observe_view(
                &request.export,
                &HomeSnapshotViewObservation {
                    receipt: request.view.clone(),
                    bound_volume: None,
                },
            )
            .await?;
        let name = spec::name(request)?;
        let pod = schedule_export_pod(self.provider.export_pods(), &desired, &name)
            .await
            .map_err(|error| match error {
                ExportScheduleError::Read(error) => failure("read snapshot exporter", error),
                ExportScheduleError::Create(error) => failure("schedule snapshot exporter", error),
            })?;
        let receipt = self.export_job_receipt(request, &pod)?;
        self.export_job_observation(request, receipt, &pod, &view)
            .await
    }

    // formal: blocked — Require the original receipt and legal exporter phase order. | Kubernetes named Pod and view observations | Read the retained Pod and check the original receipt and the two actual phases. | provider::home_volumes_api::snapshot_jobs::tests::recorded_job_loss_replacement_or_regression_never_reschedules
    async fn observe_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
        previous: &HomeSnapshotExportJobObservation,
    ) -> Result<HomeSnapshotExportJobObservation> {
        previous.receipt.validate_for(request)?;
        let pod = self.read_export_job(request).await?.ok_or_else(invalid)?;
        let receipt = self.export_job_receipt(request, &pod)?;
        if !export_observation_receipt_matches(
            job_receipt_fields(&previous.receipt),
            job_receipt_fields(&receipt),
        ) {
            return Err(invalid());
        }
        let current = self
            .export_job_observation(request, receipt, &pod, &previous.view)
            .await?;
        if !export_observation_transition(export_phase(previous.phase), export_phase(current.phase))
        {
            return Err(invalid());
        }
        Ok(current)
    }

    // formal: blocked — Forward the original typed archive authority. | Kubernetes exporter and CheckpointArchiveStore through transfer::upload | Preserve the live request and original storage port. | provider::home_volumes_api::snapshot_jobs::transfer::tests::full_upload_checks_receipt_stream_remote_success_and_original_pod
    async fn upload_export(
        &self,
        request: &HomeSnapshotExportJobRequest,
        ready: &HomeSnapshotExportJobObservation,
        store: &dyn cma_sandbox_contract::hosted::checkpoint_store::CheckpointArchiveStore,
    ) -> Result<HomeSnapshotExportReceipt> {
        transfer::upload(self, request, ready, store).await
    }

    // formal: blocked — Forward the original fenced Pod retirement. | Kubernetes named Pod removal through cleanup::remove | Preserve the exact original request and optional receipt. | provider::home_volumes_api::snapshot_jobs::tests::job_cleanup_preserves_replacements_and_waits_for_finalizers_without_source_reads
    async fn remove_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
        receipt: Option<&HomeSnapshotExportJobReceipt>,
    ) -> Result<()> {
        cleanup::remove(self, request, receipt).await
    }
}

// formal: no decision — Borrow every original job-receipt field.
fn job_receipt_fields(receipt: &HomeSnapshotExportJobReceipt) -> ExportObservationReceipt<'_> {
    let HomeSnapshotExportJobReceipt {
        request_sha256,
        pod_reference,
        pod_generation,
    } = receipt;
    ExportObservationReceipt {
        request_digest: request_sha256,
        reference: pod_reference,
        generation: pod_generation,
    }
}

// formal: no decision — Borrow every original view-receipt field.
fn view_receipt_fields(receipt: &crate::HomeSnapshotViewReceipt) -> ExportObservationReceipt<'_> {
    let crate::HomeSnapshotViewReceipt {
        request_sha256,
        volume_reference,
        volume_generation,
    } = receipt;
    ExportObservationReceipt {
        request_digest: request_sha256,
        reference: volume_reference,
        generation: volume_generation,
    }
}

#[cfg(test)]
#[path = "home_snapshot_jobs_tests.rs"]
mod tests;
