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

// formal: core — Keep the deterministic 52-byte name from the exact typed request digest. | cma_sandbox_adapter::home_snapshot_view_policy::home_view_name_prefix
pub(super) fn name(request: &HomeSnapshotRequest) -> String {
    home_snapshot_name(&request.computed_sha256()).expect("SHA-256 is rendered in lowercase hex")
}

// formal: no decision — Decode the original typed annotation.
pub(super) fn recorded_request(snapshot: &DynamicObject) -> Result<HomeSnapshotRequest> {
    serde_json::from_str(recorded_home_snapshot_request(snapshot).ok_or_else(invalid)?)
        .map_err(|_| invalid())
}

// formal: core — Preserve typed validation and scope before checking the class and building the manifest. | cma_sandbox_adapter::home_snapshot_identity_policy::home_snapshot_class_allowed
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

// formal: core — Require exact typed authority and dynamic spec before filling the original receipt. | cma_sandbox_adapter::home_snapshot_identity_policy::home_snapshot_spec_matches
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

// formal: core — Keep exact captured_at spelling and original observation error messages. | cma_sandbox_adapter::home_snapshot_identity_policy::home_snapshot_capture_valid
pub(super) fn observe(
    receipt: HomeSnapshotReceipt,
    snapshot: &DynamicObject,
) -> Result<HomeSnapshotObservation> {
    let status = observed_home_snapshot(snapshot).map_err(|error| match error {
        HomeSnapshotStatusError::Releasing => {
            AdapterError::Unavailable("home snapshot release is pending".into())
        }
        HomeSnapshotStatusError::CaptureFailed => {
            AdapterError::Unavailable("home snapshot controller reported a capture failure".into())
        }
        HomeSnapshotStatusError::Conflict => invalid(),
    })?;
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
