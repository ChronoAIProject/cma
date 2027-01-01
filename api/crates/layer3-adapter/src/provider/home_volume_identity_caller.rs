use cma_sandbox_adapter::{
    home_volume_identity::{
        check_home_claim_origin, desired_home_claim, home_claim_name, project_home_claim_mode,
        recorded_home_claim_request, validate_home_claim_identity, validate_home_claim_storage,
        HomeClaimInputs,
    },
    home_volume_identity_policy::{home_claim_policy_allowed, home_claim_scope_allowed},
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;

use crate::{
    agent_sandbox::{NativePoolHomeOrigin, NATIVE_HOME_ANNOTATION, NATIVE_HOME_REQUEST_LABEL},
    AdapterError, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, Result,
};

// formal: no decision — Decode the original typed recorded allocation.
pub(super) fn recorded_request(claim: &PersistentVolumeClaim) -> Result<HomeVolumeRequest> {
    recorded_home_claim_request(claim).map_err(|_| invalid())
}

// formal: core — Name the same volume using its actual bounded digest prefix. | cma_sandbox_adapter::home_snapshot_view_policy::home_view_name_prefix
pub(super) fn claim_name(request: &HomeVolumeRequest) -> String {
    home_claim_name(&request.volume_id)
}

// formal: core — Check the original namespace and controller string grammars. | cma_sandbox_adapter::home_volume_identity_policy::home_claim_scope_allowed
pub(super) fn validate_scope(namespace: &str, controller: &str) -> Result<()> {
    if !home_claim_scope_allowed(namespace.as_bytes(), controller.as_bytes()) {
        return Err(invalid());
    }
    Ok(())
}

// formal: core — Qualify the original legacy source and storage labels. | cma_sandbox_adapter::home_volume_identity_policy::home_claim_policy_allowed
pub(super) fn validate_policy(policy: &HomeVolumePolicy) -> Result<()> {
    if !home_claim_policy_allowed(
        project_home_claim_mode(policy.mode),
        policy.storage_class.as_bytes(),
        policy.template_name.as_bytes(),
    ) {
        return Err(invalid());
    }
    Ok(())
}

// formal: core — Validate the typed request, scope and legacy storage policy before encoding it. | cma_sandbox_adapter::home_volume_identity_policy::home_claim_scope_allowed
pub(super) fn desired_claim(
    namespace: &str,
    controller: &str,
    request: &HomeVolumeRequest,
) -> Result<PersistentVolumeClaim> {
    request.validate()?;
    validate_scope(namespace, controller)?;
    validate_policy(&request.policy)?;
    let request_json = serde_json::to_string(request).map_err(|_| invalid())?;
    let digest = request.computed_sha256();
    desired_home_claim(HomeClaimInputs {
        namespace,
        controller,
        name: &claim_name(request),
        storage_class: &request.policy.storage_class,
        capacity_gib: request.policy.capacity_gib,
        template_name: &request.policy.template_name,
        request_json: &request_json,
        request_digest: &digest,
    })
    .map_err(|_| invalid())
}

// formal: core — Validate the native origin if present, then all recorded PVC custody. | cma_sandbox_adapter::home_volume_identity_policy::home_claim_origin_matches
pub(super) fn validate_claim(
    namespace: &str,
    controller: &str,
    request: &HomeVolumeRequest,
    claim: &PersistentVolumeClaim,
) -> Result<HomeVolumeReceipt> {
    let mut desired = desired_claim(namespace, controller, request)?;
    if let Some(encoded) = claim
        .metadata
        .annotations
        .as_ref()
        .and_then(|values| values.get(NATIVE_HOME_ANNOTATION))
    {
        let origin: NativePoolHomeOrigin = serde_json::from_str(encoded).map_err(|_| invalid())?;
        origin.validate_for(namespace, controller, request)?;
        check_home_claim_origin(
            claim,
            &origin.pvc_uid,
            &request.computed_sha256(),
            NATIVE_HOME_REQUEST_LABEL,
        )
        .map_err(|_| invalid())?;
        desired.metadata.name = Some(origin.storage_reference()?);
    }
    validate_storage(namespace, controller, request, claim)?;
    let uid = validate_home_claim_identity(&desired, claim, request).map_err(|_| invalid())?;
    Ok(HomeVolumeReceipt {
        native_authority: None,
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: desired.metadata.name.ok_or_else(invalid)?,
        storage_generation: uid.to_owned(),
    })
}

// formal: core — Check the actual storage and exact snapshot source. | cma_sandbox_adapter::home_export_job_shape::export_shapes_match
pub(super) fn validate_storage(
    namespace: &str,
    controller: &str,
    request: &HomeVolumeRequest,
    claim: &PersistentVolumeClaim,
) -> Result<()> {
    let desired = desired_claim(namespace, controller, request)?;
    validate_home_claim_storage(&desired, claim).map_err(|_| invalid())
}

// formal: no decision — Construct the original durable Home identity refusal.
fn invalid() -> AdapterError {
    AdapterError::Rejected(
        "durable home identity, lineage or storage policy is inconsistent".into(),
    )
}
