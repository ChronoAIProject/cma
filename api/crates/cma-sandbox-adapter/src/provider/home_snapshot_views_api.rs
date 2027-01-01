use crate::{
    home_export_job_release_policy::ExportPodFields,
    home_export_job_shape::{export_shapes_match, ExportShapeField},
    home_export_observation_policy::{
        export_observation_receipt_matches, ExportObservationReceipt,
    },
    home_snapshot_views::{
        create_home_view, inventory_home_views, release_home_view, HomeViewCreateError,
        HomeViewInventoryError, HomeViewReleaseError,
    },
    home_view_lifecycle_policy::{home_view_source_check, HomeViewSourceCheck},
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;

use crate::{
    AdapterError, HomeSnapshotExportRequest, HomeSnapshotObservation, HomeSnapshotReceipt,
    HomeSnapshotStore, HomeSnapshotViewInventoryEntry, HomeSnapshotViewObservation,
    HomeSnapshotViewReceipt, HomeSnapshotViewStore, Result,
};

use super::{failure, PersistentHomeVolumes};

#[path = "home_snapshot_view_identity_api.rs"]
mod identity;

impl PersistentHomeVolumes {
    // formal: blocked — Forward the proved deterministic claimed view name to kube. | Kubernetes GET and Sandbox Adapter home_view_name | Read the original calculated view name from the recorded namespace. | provider::home_volumes_api::snapshot_views::tests::allocation_returns_pending_and_replays_one_distinct_snapshot_derived_volume
    async fn read_view(
        &self,
        request: &HomeSnapshotExportRequest,
    ) -> Result<Option<PersistentVolumeClaim>> {
        self.provider.claims()
            .get_opt(&identity::name(request)?)
            .await
            .map_err(|error| failure("read snapshot export view", error))
    }

    // formal: blocked — Verify the observed exact identity of the typed restore view. | Kubernetes PVC and Sandbox Adapter validate_home_view | Use the actual claim and the unchanged checked request and source. | provider::home_volumes_api::snapshot_views::tests::view_identity_rejects_cross_owner_source_and_policy_changes
    fn view_receipt(
        &self,
        request: &HomeSnapshotExportRequest,
        claim: &PersistentVolumeClaim,
    ) -> Result<HomeSnapshotViewReceipt> {
        identity::receipt(self.provider.namespace(), self.provider.controller(), request, claim)
    }

    // formal: blocked — Read the actual Snapshot and compare every recorded source field. | Kubernetes Snapshot and Sandbox Adapter export_shapes_match | Retain all original source fields in the comparison. | provider::home_volumes_api::snapshot_views::tests::snapshot_uid_must_survive_allocation_and_first_observed_binding
    async fn verify_view_source(&self, request: &HomeSnapshotExportRequest) -> Result<()> {
        let observed = self
            .observe_snapshot(&request.snapshot, &request.observation)
            .await?;
        if !export_shapes_match(
            &snapshot_observation_fields(&request.observation),
            &snapshot_observation_fields(&observed),
        ) {
            return Err(identity::invalid());
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl HomeSnapshotViewStore for PersistentHomeVolumes {
    // formal: blocked — Return only the Adapter's complete list of checked signatures. | Kubernetes list and Sandbox Adapter inventory_home_views | Preserve the complete checked inventory and earlier refusal. | provider::home_volumes_api::snapshot_views::tests::inventory_is_scoped_paginated_and_includes_failed_and_deleting_views
    async fn view_inventory(&self) -> Result<Vec<HomeSnapshotViewInventoryEntry>> {
        inventory_home_views(self.provider.claims(), self.provider.controller(), |claim| {
            let request = identity::recorded_request(claim)?;
            let receipt = self.view_receipt(&request, claim)?;
            Ok((
                receipt.volume_reference.clone(),
                HomeSnapshotViewInventoryEntry { request, receipt },
            ))
        })
        .await
        .map_err(|error| match error {
            HomeViewInventoryError::Provider(error) => failure("list snapshot export views", error),
            HomeViewInventoryError::Record(error) => error,
            HomeViewInventoryError::Conflict => identity::invalid(),
        })
    }

    // formal: blocked — Compare the actual source both before scheduling and before reporting the new binding. | Kubernetes PVC and Sandbox Adapter export_shapes_match | Require the original source on both sides of scheduling. | provider::home_volumes_api::snapshot_views::tests::snapshot_uid_must_survive_allocation_and_first_observed_binding
    async fn prepare_view(
        &self,
        request: &HomeSnapshotExportRequest,
    ) -> Result<HomeSnapshotViewObservation> {
        let desired = identity::desired(self.provider.namespace(), self.provider.controller(), request)?;
        self.verify_view_source(request).await?;
        let claim = create_home_view(self.provider.claims(), &desired, || self.read_view(request))
            .await
            .map_err(|error| match error {
                HomeViewCreateError::Read(error) => error,
                HomeViewCreateError::Provider(error) => {
                    failure("allocate snapshot export view", error)
                }
            })?;
        let receipt = self.view_receipt(request, &claim)?;
        // Kubernetes resolves dataSource by name before binding.
        self.verify_view_source(request).await?;
        identity::observe(receipt, &claim)
    }

    // formal: blocked — Recheck the source until first binding and require exact later binding identity. | Kubernetes PVC and Sandbox Adapter home_view_source_check | Retain first-binding verification and the exact disk on later observation. | provider::home_volumes_api::snapshot_views::tests::verified_binding_survives_snapshot_removal_but_never_changes_disk
    async fn observe_view(
        &self,
        request: &HomeSnapshotExportRequest,
        previous: &HomeSnapshotViewObservation,
    ) -> Result<HomeSnapshotViewObservation> {
        previous.receipt.validate_for(request)?;
        let claim = self
            .read_view(request)
            .await?
            .ok_or_else(identity::invalid)?;
        let receipt = self.view_receipt(request, &claim)?;
        if !export_observation_receipt_matches(
            receipt_fields(&previous.receipt),
            receipt_fields(&receipt),
        ) {
            return Err(identity::invalid());
        }
        let observed = identity::observe(receipt, &claim)?;
        match home_view_source_check(
            previous.bound_volume.as_deref(),
            observed.bound_volume.as_deref(),
        ) {
            HomeViewSourceCheck::ConfirmSource => self.verify_view_source(request).await?,
            HomeViewSourceCheck::ChangedBinding => return Err(identity::invalid()),
            HomeViewSourceCheck::SameBinding => (),
        }
        Ok(observed)
    }

    // formal: blocked — Retire only the original validated authority, with the actual resource version. | Kubernetes DELETE and Sandbox Adapter export_release_action | Use the exact retained view and checked provider version. | provider::home_volumes_api::snapshot_views::tests::view_release_requires_a_version_and_a_complete_later_observation
    async fn remove_view(
        &self,
        request: &HomeSnapshotExportRequest,
        receipt: Option<&HomeSnapshotViewReceipt>,
    ) -> Result<()> {
        request.validate()?;
        if let Some(receipt) = receipt {
            receipt.validate_for(request)?;
        }
        let Some(claim) = self.read_view(request).await? else {
            return Ok(());
        };
        let captured = self.view_receipt(request, &claim)?;
        release_home_view(
            self.provider.claims(),
            receipt.map(release_fields),
            release_fields(&captured),
            &claim,
            self.read_view(request),
        )
        .await
        .map_err(|error| match error {
            HomeViewReleaseError::Conflict => identity::invalid(),
            HomeViewReleaseError::Provider(error) => {
                failure("release exact snapshot export view", error)
            }
            HomeViewReleaseError::Observe(error) => error,
            HomeViewReleaseError::Pending => {
                AdapterError::Unavailable("snapshot export view release is still pending".into())
            }
        })
    }
}

// formal: no decision — Borrow every typed snapshot observation field.
fn snapshot_observation_fields(observation: &HomeSnapshotObservation) -> [ExportShapeField<'_>; 7] {
    use ExportShapeField::{Flag, Presence, Text};

    let HomeSnapshotObservation {
        receipt,
        captured_at,
        ready,
    } = observation;
    let HomeSnapshotReceipt {
        capture_id,
        request_sha256,
        snapshot_reference,
        snapshot_generation,
    } = receipt;
    [
        Text(capture_id),
        Text(request_sha256),
        Text(snapshot_reference),
        Text(snapshot_generation),
        Presence(captured_at.is_some()),
        Text(captured_at.as_deref().unwrap_or_default()),
        Flag(*ready),
    ]
}

// formal: no decision — Borrow every typed restore view receipt field.
fn receipt_fields(receipt: &HomeSnapshotViewReceipt) -> ExportObservationReceipt<'_> {
    let HomeSnapshotViewReceipt {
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

// formal: no decision — Carry the exact digest, name and UID for provider release.
fn release_fields(receipt: &HomeSnapshotViewReceipt) -> ExportPodFields<'_> {
    let HomeSnapshotViewReceipt {
        request_sha256,
        volume_reference,
        volume_generation,
    } = receipt;
    ExportPodFields {
        digest: request_sha256,
        name: volume_reference,
        uid: volume_generation,
    }
}

#[cfg(test)]
#[path = "home_snapshot_views_tests.rs"]
pub(super) mod tests;
