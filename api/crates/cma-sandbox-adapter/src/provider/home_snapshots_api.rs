use crate::{
    home_export_job_release_policy::ExportPodFields,
    home_export_job_shape::{export_shapes_match, ExportShapeField},
    home_snapshot_capture_progress::{snapshot_capture_progress, CaptureProgress},
    home_snapshots::{
        create_home_snapshot, inventory_home_snapshots, release_home_snapshot,
        HomeSnapshotCreateError, HomeSnapshotInventoryError, HomeSnapshotReleaseError,
    },
};
use kube::api::DynamicObject;

use crate::{
    AdapterError, HomeSnapshotInventoryEntry, HomeSnapshotObservation, HomeSnapshotReceipt,
    HomeSnapshotRequest, HomeSnapshotStore, HomeVolumeStore, Result,
};

use super::{failure, PersistentHomeVolumes};

#[path = "home_snapshot_identity_api.rs"]
mod identity;

impl PersistentHomeVolumes {
    // formal: blocked — Pass the deterministic checked name to the namespaced read. | Kubernetes GET and Sandbox Adapter home_snapshot_name | Read the original checked name in the original namespace. | provider::home_volumes_api::snapshots::tests::allocation_returns_pending_and_retries_without_recapturing
    async fn read_snapshot(&self, request: &HomeSnapshotRequest) -> Result<Option<DynamicObject>> {
        self.provider.templates()
            .get_opt(&identity::name(request))
            .await
            .map_err(|error| failure("read home snapshot", error))
    }

    // formal: blocked — Qualify the actual Snapshot with the original typed source. | Kubernetes DynamicObject and Sandbox Adapter validate_home_snapshot | Return the actual identity only after checking canonical source fields. | provider::home_volumes_api::snapshots::tests::snapshot_keeps_original_timestamp_spelling_and_refuses_extra_source_fields
    fn snapshot_receipt(
        &self,
        request: &HomeSnapshotRequest,
        snapshot: &DynamicObject,
    ) -> Result<HomeSnapshotReceipt> {
        identity::receipt(self.provider.namespace(), self.provider.controller(), request, snapshot)
    }
}

#[async_trait::async_trait]
impl HomeSnapshotStore for PersistentHomeVolumes {
    // formal: blocked — Return the complete unique inventory and original error messages. | Kubernetes list and Sandbox Adapter inventory_home_snapshots | Return the complete checked set and original inventory errors. | provider::home_volumes_api::snapshots::tests::inventory_includes_pending_and_failed_captures_for_durable_cleanup
    async fn snapshot_inventory(&self) -> Result<Vec<HomeSnapshotInventoryEntry>> {
        inventory_home_snapshots(self.provider.templates(), self.provider.controller(), |snapshot| {
            let request = identity::recorded_request(snapshot)?;
            let receipt = self.snapshot_receipt(&request, snapshot)?;
            Ok((
                receipt.snapshot_reference.clone(),
                HomeSnapshotInventoryEntry { request, receipt },
            ))
        })
        .await
        .map_err(|error| match error {
            HomeSnapshotInventoryError::Provider(error) => failure("list home snapshots", error),
            HomeSnapshotInventoryError::Record(error) => error,
            HomeSnapshotInventoryError::DuplicateName => {
                AdapterError::Rejected("home snapshot inventory repeats an identity".into())
            }
            HomeSnapshotInventoryError::RepeatedCursor => {
                AdapterError::Rejected("home snapshot inventory did not advance".into())
            }
        })
    }

    // formal: blocked — Verify the original source around a single authorized provider creation. | Kubernetes create and Sandbox Adapter create_home_snapshot | Keep original source checks around a single authorized provider creation. | provider::home_volumes_api::snapshots::tests::source_replacement_during_allocation_cannot_be_accepted
    async fn prepare_snapshot(
        &self,
        request: &HomeSnapshotRequest,
    ) -> Result<HomeSnapshotObservation> {
        let desired = identity::desired(self.provider.namespace(), self.provider.controller(), request)?;
        self.verify(&request.home).await?;
        let snapshot =
            create_home_snapshot(self.provider.templates(), &desired, || self.read_snapshot(request))
                .await
                .map_err(|error| match error {
                    HomeSnapshotCreateError::Read(error) => error,
                    HomeSnapshotCreateError::Provider(error) => {
                        failure("allocate home snapshot", error)
                    }
                })?;
        let receipt = self.snapshot_receipt(request, &snapshot)?;
        // A deleted/recreated claim must not authorize a snapshot of a different disk.
        self.verify(&request.home).await?;
        identity::observe(receipt, &snapshot)
    }

    // formal: blocked — Confirm the original capture boundary, source and progress in their existing order. | Kubernetes read and Sandbox Adapter snapshot_capture_progress | Preserve the original capture and readiness order. | provider::home_volumes_api::snapshots::tests::snapshot_observation_preserves_capture_boundary_refusal_ahead_of_ready_loss
    async fn observe_snapshot(
        &self,
        request: &HomeSnapshotRequest,
        previous: &HomeSnapshotObservation,
    ) -> Result<HomeSnapshotObservation> {
        let receipt = &previous.receipt;
        receipt.validate_for(request)?;
        let snapshot = self.read_snapshot(request).await?.ok_or_else(|| {
            AdapterError::Rejected("the recorded home snapshot no longer exists".into())
        })?;
        if !export_shapes_match(
            &receipt_fields(receipt),
            &receipt_fields(&self.snapshot_receipt(request, &snapshot)?),
        ) {
            return Err(AdapterError::Rejected(
                "the recorded home snapshot changed identity".into(),
            ));
        }
        let observed = identity::observe(receipt.clone(), &snapshot)?;
        match snapshot_capture_progress(
            previous.captured_at.as_deref(),
            observed.captured_at.as_deref(),
            previous.ready,
            observed.ready,
        ) {
            CaptureProgress::RecheckSource { reject_prior_ready } => {
                self.verify(&request.home).await?;
                if reject_prior_ready {
                    return Err(snapshot_ready_lost());
                }
            }
            CaptureProgress::BoundaryChanged => {
                return Err(AdapterError::Rejected(
                    "the recorded home snapshot moved its capture boundary".into(),
                ))
            }
            CaptureProgress::ReadyLost => return Err(snapshot_ready_lost()),
            CaptureProgress::Stable => (),
        }
        Ok(observed)
    }

    // formal: blocked — Require the same original Snapshot and checked version before exact deletion. | Kubernetes DELETE and Sandbox Adapter export_release_action | Use the exact original Snapshot and resource version before deletion. | provider::home_volumes_api::snapshots::tests::snapshot_release_reports_missing_version_before_any_delete
    async fn remove_snapshot(
        &self,
        request: &HomeSnapshotRequest,
        receipt: Option<&HomeSnapshotReceipt>,
    ) -> Result<()> {
        request.validate()?;
        if let Some(receipt) = receipt {
            receipt.validate_for(request)?;
        }
        let Some(snapshot) = self.read_snapshot(request).await? else {
            return Ok(());
        };
        let captured = self.snapshot_receipt(request, &snapshot)?;
        if let Some(receipt) = receipt {
            if !export_shapes_match(&receipt_fields(receipt), &receipt_fields(&captured)) {
                return Err(AdapterError::Rejected(
                    "home snapshot cleanup target was replaced".into(),
                ));
            }
        }
        release_home_snapshot(
            self.provider.templates(),
            ExportPodFields {
                digest: &captured.request_sha256,
                name: &captured.snapshot_reference,
                uid: &captured.snapshot_generation,
            },
            &snapshot,
            self.read_snapshot(request),
        )
        .await
        .map_err(|error| match error {
            HomeSnapshotReleaseError::MissingVersion => {
                AdapterError::Rejected("home snapshot has no resource version".into())
            }
            HomeSnapshotReleaseError::Provider(error) => {
                failure("release exact home snapshot", error)
            }
            HomeSnapshotReleaseError::Observe(error) => error,
            HomeSnapshotReleaseError::Pending => {
                AdapterError::Unavailable("home snapshot release is still pending".into())
            }
        })
    }
}

// formal: no decision — Construct the original lost-readiness rejection.
fn snapshot_ready_lost() -> AdapterError {
    AdapterError::Rejected("the recorded home snapshot lost its ready state".into())
}

// formal: no decision — Borrow all original Snapshot receipt fields.
fn receipt_fields(receipt: &HomeSnapshotReceipt) -> [ExportShapeField<'_>; 4] {
    let HomeSnapshotReceipt {
        capture_id,
        request_sha256,
        snapshot_reference,
        snapshot_generation,
    } = receipt;
    [
        ExportShapeField::Text(capture_id),
        ExportShapeField::Text(request_sha256),
        ExportShapeField::Text(snapshot_reference),
        ExportShapeField::Text(snapshot_generation),
    ]
}

#[cfg(test)]
#[path = "home_snapshots_tests.rs"]
mod tests;
