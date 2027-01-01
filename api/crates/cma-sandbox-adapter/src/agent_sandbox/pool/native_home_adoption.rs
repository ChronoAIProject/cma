//! Native Home provider reads and ordered annotation writes.

use std::future::Future;

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde_json::json;

use super::{native_home_adoption_policy::runtime_home_precedence, NATIVE_HOME_ANNOTATION};
use crate::agent_sandbox::{
    assignment_policy::assignment_label_matches, lifecycle::LifecycleError,
};

// formal: blocked — Read the original member and PVC after Claim qualification. | Tokio join and Kubernetes GET | Qualify the member result before reading the PVC result. | native_home_adoption::claim_and_member_checks_precede_the_rest_of_the_graph
pub async fn read_adoption_dependents<E>(
    members: &Api<DynamicObject>,
    volumes: &Api<PersistentVolumeClaim>,
    name: &str,
    volume_name: &str,
    qualify_member: impl FnOnce(&DynamicObject) -> Result<(), E>,
) -> Result<(DynamicObject, PersistentVolumeClaim), E>
where
    E: From<LifecycleError>,
{
    let (member, volume) = tokio::join!(members.get(name), volumes.get(volume_name));
    let member = member.map_err(LifecycleError::Provider)?;
    qualify_member(&member)?;
    let volume = volume.map_err(LifecycleError::Provider)?;
    Ok((member, volume))
}

// formal: blocked — Read a fresh original Claim, member and PVC in parallel. | Tokio join and Kubernetes GET | Keep Claim qualification first, then member, then the retained PVC. | native_home_adoption::claim_and_member_checks_precede_the_rest_of_the_graph
pub async fn read_published_home<E>(
    claim: impl Future<Output = Result<DynamicObject, kube::Error>>,
    members: &Api<DynamicObject>,
    volumes: &Api<PersistentVolumeClaim>,
    (member_name, volume_name): (&str, &str),
    qualify_claim: impl FnOnce(&DynamicObject) -> Result<(), E>,
    qualify_member: impl FnOnce(&DynamicObject) -> Result<(), E>,
) -> Result<(DynamicObject, PersistentVolumeClaim), E>
where
    E: From<LifecycleError>,
{
    let (claim, member, volume) =
        tokio::join!(claim, members.get(member_name), volumes.get(volume_name));
    let claim = claim.map_err(LifecycleError::Provider)?;
    qualify_claim(&claim)?;
    let member = member.map_err(LifecycleError::Provider)?;
    qualify_member(&member)?;
    let volume = volume.map_err(LifecycleError::Provider)?;
    Ok((member, volume))
}

// formal: blocked — Patch the original provider object only when its annotation differs. | Kubernetes resourceVersion merge patch and exact annotation read | Preserve the caller's name and observed UID and version. The caller must qualify the returned object before admitting it. | native_home_adoption::annotation_patch_uses_the_observed_uid_and_version
pub async fn publish_home_annotation(
    api: &Api<DynamicObject>,
    name: &str,
    original: &DynamicObject,
    encoded: &str,
) -> Result<Option<DynamicObject>, LifecycleError> {
    if assignment_label_matches(
        original
            .annotations()
            .get(NATIVE_HOME_ANNOTATION)
            .map(String::as_str),
        Some(encoded),
    ) {
        return Ok(None);
    }
    write_home_annotation(api, name, original, encoded).await.map(Some)
}

// formal: blocked — Publish the original retained Home annotation on the exact object already qualified by the caller. | Kubernetes merge PATCH with UID and resourceVersion | Return the acknowledged object so the caller can check its identity and annotation. | native_home_adoption::annotation_patch_uses_the_observed_uid_and_version
pub async fn write_home_annotation(
    api: &Api<DynamicObject>,
    name: &str,
    original: &DynamicObject,
    encoded: &str,
) -> Result<DynamicObject, LifecycleError> {
    let body = json!({"metadata":{
        "uid": original.uid(),
        "resourceVersion": original.resource_version(),
        "annotations": {NATIVE_HOME_ANNOTATION: encoded}
    }});
    api.patch(name, &PatchParams::default(), &Patch::Merge(body))
        .await
        .map_err(LifecycleError::Provider)
}

// formal: blocked — Start both original native policy and Home proofs and preserve refusal precedence. | Tokio join and the original opaque provider error | A binding hold yields to the concurrent Home refusal when present. | native_home_adoption::admission_preserves_home_observation_and_original_error_precedence
pub async fn admit_native_home<T, E: Clone>(
    policy: impl Future<Output = Result<(), E>>,
    home: impl Future<Output = Result<T, E>>,
    binding_hold: impl FnOnce(&E) -> bool,
) -> Result<T, E> {
    let (policy, actual) = tokio::join!(policy, home);
    let policy = policy.as_ref().err();
    let hold = policy.is_some_and(binding_hold);
    if let Some(error) = runtime_home_precedence(policy, actual.as_ref().err(), hold) {
        return Err(error.clone());
    }
    actual
}
