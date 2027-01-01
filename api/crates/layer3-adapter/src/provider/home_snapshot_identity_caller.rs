use cma_sandbox_adapter::{
    home_export_job_shape::export_shapes_match,
    home_snapshot_identity::{
        desired_home_snapshot, home_snapshot_name, observed_home_snapshot,
        recorded_home_snapshot_request, validate_home_snapshot, HomeSnapshotIdentityError,
        HomeSnapshotInputs, HomeSnapshotStatusError,
    },
    home_snapshot_identity_policy::home_snapshot_class_allowed,
};
use kube::api::DynamicObject;

use super::super::export_authority_fields::snapshot_authority_fields;
use crate::{
    AdapterError, HomeSnapshotObservation, HomeSnapshotReceipt, HomeSnapshotRequest, Result,
};
pub(super) use cma_sandbox_adapter::home_snapshot_identity::LABEL;

// formal: blocked — Keep the deterministic name from the exact typed request digest. | Sandbox Contract request digest and Sandbox Adapter home_snapshot_name | Preserve the original 52-byte name. | provider::home_volumes::snapshots::tests::allocation_returns_pending_and_retries_without_recapturing
pub(super) fn name(request: &HomeSnapshotRequest) -> String {
    home_snapshot_name(&request.computed_sha256()).expect("SHA-256 is rendered in lowercase hex")
}

// formal: no decision — Decode the original typed annotation.
pub(super) fn recorded_request(snapshot: &DynamicObject) -> Result<HomeSnapshotRequest> {
    serde_json::from_str(recorded_home_snapshot_request(snapshot).ok_or_else(invalid)?)
        .map_err(|_| invalid())
}

// formal: blocked — Build the desired snapshot from the original request and scope. | Typed request validation, Serde and Kubernetes snapshot manifest | Keep validation and the original class rule before rendering. | provider::home_volumes::snapshots::tests::snapshot_keeps_original_timestamp_spelling_and_refuses_extra_source_fields
pub(super) fn desired(
    namespace: &str,
    controller: &str,
    request: &HomeSnapshotRequest,
) -> Result<DynamicObject> {
    request.validate()?;
    super::super::identity::validate_scope(namespace, controller)?;
    if !home_snapshot_class_allowed(request.snapshot_class.as_bytes()) {
        return Err(invalid());
    }
    let name = name(request);
    let request_json = serde_json::to_string(request).map_err(|_| invalid())?;
    desired_home_snapshot(HomeSnapshotInputs {
        namespace,
        controller,
        name: &name,
        digest: &request.computed_sha256(),
        class: &request.snapshot_class,
        source_pvc: &request.home.receipt.storage_reference,
        request_json: &request_json,
    })
    .map_err(|_| invalid())
}

// formal: blocked — Require exact typed authority and dynamic spec before filling the original receipt. | Kubernetes DynamicObject, Serde and Sandbox Adapter validate_home_snapshot | Bind the exact request and provider object before returning its UID. | provider::home_volumes::snapshots::tests::snapshot_keeps_original_timestamp_spelling_and_refuses_extra_source_fields
pub(super) fn receipt(
    namespace: &str,
    controller: &str,
    request: &HomeSnapshotRequest,
    snapshot: &DynamicObject,
) -> Result<HomeSnapshotReceipt> {
    let expected = desired(namespace, controller, request)?;
    let uid = validate_home_snapshot(&expected, snapshot, controller, || {
        let prior = recorded_request(snapshot)?;
        if !export_shapes_match(
            &snapshot_authority_fields(request),
            &snapshot_authority_fields(&prior),
        ) {
            return Err(invalid());
        }
        Ok(())
    })
    .map_err(|error| match error {
        HomeSnapshotIdentityError::Conflict => invalid(),
        HomeSnapshotIdentityError::Record(error) => error,
    })?;
    let receipt = HomeSnapshotReceipt {
        capture_id: request.capture_id.clone(),
        request_sha256: request.computed_sha256(),
        snapshot_reference: name(request),
        snapshot_generation: uid.to_owned(),
    };
    receipt.validate_for(request)?;
    Ok(receipt)
}

// formal: blocked — Keep exact captured_at spelling and original observation errors. | Kubernetes status and Sandbox Adapter observed_home_snapshot | Preserve the checked timestamp and the three exact refusal outcomes. | provider::home_volumes::snapshots::tests::snapshot_keeps_original_timestamp_spelling_and_refuses_extra_source_fields
pub(super) fn observe(
    receipt: HomeSnapshotReceipt,
    snapshot: &DynamicObject,
) -> Result<HomeSnapshotObservation> {
    let status = observed_home_snapshot(snapshot).map_err(status_error)?;
    Ok(HomeSnapshotObservation {
        receipt,
        captured_at: status.captured_at.map(str::to_owned),
        ready: status.ready,
    })
}

// formal: no decision — Construct the original Snapshot identity refusal.
fn invalid() -> AdapterError {
    AdapterError::Rejected("home snapshot storage identity is inconsistent".into())
}

// formal: blocked — Map the raw Adapter Snapshot status refusal. | Layer 3 AdapterError | Preserve the release, capture failure and identity error payloads. | provider::home_volumes::snapshots::identity::raw_snapshot_status_errors_keep_exact_payloads
fn status_error(error: HomeSnapshotStatusError) -> AdapterError {
    match error {
        HomeSnapshotStatusError::Releasing => {
            AdapterError::Unavailable("home snapshot release is pending".into())
        }
        HomeSnapshotStatusError::CaptureFailed => {
            AdapterError::Unavailable("home snapshot controller reported a capture failure".into())
        }
        HomeSnapshotStatusError::Conflict => invalid(),
    }
}

#[cfg(test)]
#[test]
fn raw_snapshot_status_errors_keep_exact_payloads() {
    assert!(matches!(status_error(HomeSnapshotStatusError::Releasing),
        AdapterError::Unavailable(detail) if detail == "home snapshot release is pending"));
    assert!(
        matches!(status_error(HomeSnapshotStatusError::CaptureFailed),
        AdapterError::Unavailable(detail) if detail == "home snapshot controller reported a capture failure")
    );
    assert!(matches!(status_error(HomeSnapshotStatusError::Conflict),
        AdapterError::Rejected(detail) if detail == "home snapshot storage identity is inconsistent"));
}
