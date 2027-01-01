use cma_sandbox_adapter::{
    home_export_job_shape::export_shapes_match,
    home_snapshot_view_identity::{
        desired_home_view, home_view_name, observe_home_view, recorded_home_view_request,
        validate_home_view, HomeViewClaimInputs, HomeViewIdentityError, HomeViewObservationError,
    },
    home_snapshot_view_policy::distinct_home_view_name,
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;

pub(super) use cma_sandbox_adapter::home_snapshot_view_identity::LABEL;

use super::super::export_authority_fields::export_authority_fields;
use crate::{
    AdapterError, HomeSnapshotExportRequest, HomeSnapshotViewObservation, HomeSnapshotViewReceipt,
    Result,
};

// formal: blocked — Render the original name from its canonical typed request. | Sandbox Contract request digest and Sandbox Adapter home_view_name | Preserve the exact 52-byte prefix and original refusal. | provider::home_volumes::snapshot_views::tests::allocation_returns_pending_and_replays_one_distinct_snapshot_derived_volume
pub(super) fn name(request: &HomeSnapshotExportRequest) -> Result<String> {
    home_view_name(&request.computed_sha256()?).ok_or_else(invalid)
}

// formal: no decision — Decode the exact original typed request annotation.
pub(super) fn recorded_request(claim: &PersistentVolumeClaim) -> Result<HomeSnapshotExportRequest> {
    serde_json::from_str(recorded_home_view_request(claim).ok_or_else(invalid)?)
        .map_err(|_| invalid())
}

// formal: blocked — Preserve request, scope and storage validation before rendering the restored view. | Sandbox Contract, Serde and Kubernetes PVC manifest rendering | Use the original typed request and check distinct claim identity before provider effects. | provider::home_volumes::snapshot_views::tests::view_identity_rejects_cross_owner_source_and_policy_changes
pub(super) fn desired(
    namespace: &str,
    controller: &str,
    request: &HomeSnapshotExportRequest,
) -> Result<PersistentVolumeClaim> {
    request.validate()?;
    super::super::identity::validate_scope(namespace, controller)?;
    super::super::identity::validate_policy(&request.snapshot.home.request.policy)?;
    let view = name(request)?;
    let source_pvc = &request.snapshot.home.receipt.storage_reference;
    if !distinct_home_view_name(&view, source_pvc) {
        return Err(invalid());
    }
    let request_json = serde_json::to_string(request).map_err(|_| invalid())?;
    let digest = request.computed_sha256()?;
    let policy = &request.snapshot.home.request.policy;
    desired_home_view(HomeViewClaimInputs {
        namespace,
        controller,
        digest: &digest,
        source_pvc,
        request_json: &request_json,
        storage_class: &policy.storage_class,
        capacity_gib: policy.capacity_gib,
        snapshot_reference: &request.observation.receipt.snapshot_reference,
    })
    .map_err(|_| invalid())
}

// formal: blocked — Qualify the original typed record and canonical provider fields. | Kubernetes PVC, Serde and Sandbox Adapter validate_home_view | Preserve the exact expected claim and recorded authority before returning the original receipt. | provider::home_volumes::snapshot_views::tests::view_identity_rejects_cross_owner_source_and_policy_changes
pub(super) fn receipt(
    namespace: &str,
    controller: &str,
    request: &HomeSnapshotExportRequest,
    claim: &PersistentVolumeClaim,
) -> Result<HomeSnapshotViewReceipt> {
    let expected = desired(namespace, controller, request)?;
    let uid = validate_home_view(&expected, claim, controller, || {
        let recorded = recorded_request(claim)?;
        if !export_shapes_match(
            &export_authority_fields(request),
            &export_authority_fields(&recorded),
        ) {
            return Err(invalid());
        }
        Ok(())
    })
    .map_err(|error| match error {
        HomeViewIdentityError::Conflict => invalid(),
        HomeViewIdentityError::Record(error) => error,
    })?;
    let receipt = HomeSnapshotViewReceipt {
        request_sha256: request.computed_sha256()?,
        volume_reference: name(request)?,
        volume_generation: uid.to_owned(),
    };
    receipt.validate_for(request)?;
    Ok(receipt)
}

// formal: blocked — Map the checked physical binding into the existing typed view. | Kubernetes PVC and Sandbox Adapter observe_home_view | Keep the exact bound name and original releasing and conflict responses. | provider::home_volumes::snapshot_views::tests::verified_binding_survives_snapshot_removal_but_never_changes_disk
pub(super) fn observe(
    receipt: HomeSnapshotViewReceipt,
    claim: &PersistentVolumeClaim,
) -> Result<HomeSnapshotViewObservation> {
    observe_home_view(claim)
        .map(|bound_volume| HomeSnapshotViewObservation {
            receipt,
            bound_volume: bound_volume.map(str::to_owned),
        })
        .map_err(observation_error)
}

// formal: no decision — Construct the original restored view identity error.
pub(super) fn invalid() -> AdapterError {
    AdapterError::Rejected("snapshot export view storage identity is inconsistent".into())
}

// formal: blocked — Map the raw Adapter view observation refusal. | Layer 3 AdapterError | Preserve both exact error classes and messages. | provider::home_volumes::snapshot_views::identity::raw_view_observation_errors_keep_exact_payloads
fn observation_error(error: HomeViewObservationError) -> AdapterError {
    match error {
        HomeViewObservationError::Releasing => {
            AdapterError::Unavailable("snapshot export view release is pending".into())
        }
        HomeViewObservationError::Conflict => invalid(),
    }
}

#[cfg(test)]
#[test]
fn raw_view_observation_errors_keep_exact_payloads() {
    assert!(
        matches!(observation_error(HomeViewObservationError::Releasing),
        AdapterError::Unavailable(detail) if detail == "snapshot export view release is pending")
    );
    assert!(
        matches!(observation_error(HomeViewObservationError::Conflict),
        AdapterError::Rejected(detail) if detail == "snapshot export view storage identity is inconsistent")
    );
}
