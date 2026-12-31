use cma_sandbox_adapter::{
    home_export_observation_policy::{
        export_observation_receipt_matches, export_observation_transition,
        export_observation_view_allowed, ExportLifecycle, ExportObservationReceipt,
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

#[path = "home_snapshot_job_cleanup_caller.rs"]
mod cleanup;
#[path = "home_snapshot_job_identity_caller.rs"]
mod identity;
#[path = "home_snapshot_job_spec_caller.rs"]
mod spec;
#[path = "home_snapshot_job_transfer_caller.rs"]
mod transfer;

use spec::invalid;

impl PersistentHomeVolumes {
    // formal: core — Read the Pod at the proved deterministic name. | cma_sandbox_adapter::home_export_job_name::home_export_job_prefix
    async fn read_export_job(&self, request: &HomeSnapshotExportJobRequest) -> Result<Option<Pod>> {
        read_export_pod(&self.export_pods, &spec::name(request)?)
            .await
            .map_err(|error| failure("read snapshot exporter", error))
    }

    // formal: core — Bind the live Pod to the original exporter request. | cma_sandbox_adapter::home_export_pod_identity::export_pod_metadata_matches
    fn export_job_receipt(
        &self,
        request: &HomeSnapshotExportJobRequest,
        pod: &Pod,
    ) -> Result<HomeSnapshotExportJobReceipt> {
        identity::receipt(&self.namespace, &self.controller, request, pod)
    }

    // formal: core — Preserve prior view identity and require a bound source for an active Pod. | cma_sandbox_adapter::home_export_observation_policy::export_observation_view_allowed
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
    // formal: core — Return the complete exporter inventory qualified by Adapter. | cma_sandbox_adapter::home_inventory_policy::durable_home_cursor
    async fn export_job_inventory(&self) -> Result<Vec<HomeSnapshotExportJobInventoryEntry>> {
        cleanup::inventory(self).await
    }

    // formal: core — Preserve desired view and route the exact prior Pod or one creation. | cma_sandbox_adapter::home_export_observation_policy::export_creation_route
    async fn prepare_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
    ) -> Result<HomeSnapshotExportJobObservation> {
        let desired = spec::desired(&self.namespace, &self.controller, request)?;
        let view = self
            .observe_view(
                &request.export,
                &HomeSnapshotViewObservation {
                    receipt: request.view.clone(),
                    bound_volume: None,
                },
            )
            .await?;
        let pod = schedule_export_pod(&self.export_pods, &desired, || {
            self.read_export_job(request)
        })
        .await
        .map_err(|error| match error {
            ExportScheduleError::Read(error) => error,
            ExportScheduleError::Create(error) => failure("schedule snapshot exporter", error),
        })?;
        let receipt = self.export_job_receipt(request, &pod)?;
        self.export_job_observation(request, receipt, &pod, &view)
            .await
    }

    // formal: core — Require the original receipt and preserve legal exporter phase order. | cma_sandbox_adapter::home_export_observation_policy::export_observation_transition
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

    // formal: core — Forward the original typed archive authority. | cma_sandbox_adapter::home_export_transfer_policy::export_archive_identity_matches
    async fn upload_export(
        &self,
        request: &HomeSnapshotExportJobRequest,
        ready: &HomeSnapshotExportJobObservation,
        store: &dyn crate::hosted::CheckpointArchiveStore,
    ) -> Result<HomeSnapshotExportReceipt> {
        transfer::upload(self, request, ready, store).await
    }

    // formal: core — Forward the original fenced Pod retirement. | cma_sandbox_adapter::home_export_job_release_policy::export_release_action
    async fn remove_export_job(
        &self,
        request: &HomeSnapshotExportJobRequest,
        receipt: Option<&HomeSnapshotExportJobReceipt>,
    ) -> Result<()> {
        cleanup::remove(self, request, receipt).await
    }
}

// formal: no decision — Project the exact original phase variant.
fn export_phase(phase: Phase) -> ExportLifecycle {
    match phase {
        Phase::Pending => ExportLifecycle::Pending,
        Phase::Exporting => ExportLifecycle::Exporting,
        Phase::Ready => ExportLifecycle::Ready,
        Phase::Failed => ExportLifecycle::Failed,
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
