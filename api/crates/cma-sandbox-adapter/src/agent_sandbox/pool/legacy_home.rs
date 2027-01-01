//! Legacy warm-pool Home resource verification and fenced provider writes.

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde_json::{json, Value};

use super::{
    legacy_home_policy::{legacy_home_member_matches, LegacyHomeMember},
    model_verify::contains,
    runtime_rendering::strip_resumed_native_vct_spec,
    NATIVE_HOME_ANNOTATION,
};
use crate::agent_sandbox::lifecycle::LifecycleError;
use crate::home_native_recovery::NATIVE_HOME_REQUEST_LABEL;

// formal: blocked — Verify the exact member and every observed controller reference. | Kubernetes metadata and owner list projection | Keep the observed UID, resourceVersion, namespace and complete owner list together. | legacy_home::legacy_member_requires_one_exact_live_controller
pub fn legacy_member_owned(
    member: &DynamicObject,
    expected: (&str, &str),
    authority: (&str, &str, &str),
) -> bool {
    let owners: Vec<_> = member
        .metadata
        .owner_references
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|owner| {
            (
                owner.api_version.as_str(),
                owner.kind.as_str(),
                owner.name.as_str(),
                owner.uid.as_str(),
                owner.controller,
            )
        })
        .collect();
    legacy_home_member_matches(
        &LegacyHomeMember {
            name: &member.name_any(),
            namespace: member.metadata.namespace.as_deref(),
            uid: member.metadata.uid.as_deref(),
            version: member.metadata.resource_version.as_deref(),
            deleting: member.metadata.deletion_timestamp.is_some(),
            owners: &owners,
        },
        expected,
        authority,
    )
}

// formal: blocked — Check the original first container's readiness probe. | Serde JSON pointer and null projection | Treat a missing or null probe as absent. | legacy_home::legacy_member_template_preserves_the_canonical_probe
pub fn has_readiness_probe(spec: &Value) -> bool {
    spec.pointer("/podTemplate/spec/containers/0/readinessProbe")
        .is_some_and(|value| !value.is_null())
}

// formal: blocked — Compare the member against the canonical or admitted resumed template. | Serde JSON edit and existing provider spec comparison | Check unchanged first, then empty init containers, then strip the canonical probe only if the observed member has none. | legacy_home::legacy_member_template_preserves_the_canonical_probe
pub fn matches_member_spec(actual: &Value, desired: &Value, allow_resumed_stripped: bool) -> bool {
    if contains(actual, desired) {
        return true;
    }
    if !allow_resumed_stripped {
        return false;
    }
    let mut resumed = desired.clone();
    resumed["podTemplate"]["spec"]["initContainers"] = json!([]);
    if contains(actual, &resumed) {
        return true;
    }
    if has_readiness_probe(actual) {
        return false;
    }
    strip_resumed_native_vct_spec(&mut resumed);
    contains(actual, &resumed)
}

// formal: blocked — Convert the original member to an explicitly mounted Home. | Kubernetes merge PATCH with the observed UID and resourceVersion | Send the retained origin and exact volume list with the VCT removal. | legacy_home::legacy_home_writes_keep_the_observed_uid_and_version
pub async fn convert_legacy_member(
    members: &Api<DynamicObject>,
    name: &str,
    member: &DynamicObject,
    encoded_origin: &str,
    volumes: Value,
) -> Result<(), LifecycleError> {
    let patch = json!({
        "metadata": {
            "uid": member.uid(), "resourceVersion": member.resource_version(),
            "annotations": {NATIVE_HOME_ANNOTATION: encoded_origin}
        },
        "spec": {"volumeClaimTemplates": [], "podTemplate": {"spec": {"volumes": volumes}}}
    });
    members
        .patch(name, &PatchParams::default(), &Patch::Merge(patch))
        .await
        .map(|_| ())
        .map_err(LifecycleError::Provider)
}

// formal: blocked — Publish the detached Home on the original bound PVC. | Kubernetes merge PATCH with the observed UID, resourceVersion and exact labels and annotations | Clear the observed owner references only on the PVC chosen and admitted by the caller. | legacy_home::legacy_home_writes_keep_the_observed_uid_and_version
pub async fn retain_legacy_volume(
    volumes: &Api<PersistentVolumeClaim>,
    name: &str,
    volume: &PersistentVolumeClaim,
    deployment: &str,
    allocation: &str,
    request_digest: &str,
    encoded_origin: &str,
) -> Result<PersistentVolumeClaim, LifecycleError> {
    let digest_label = request_digest
        .get(..52)
        .ok_or(LifecycleError::Rejected("invalid home allocation digest"))?;
    let patch = json!({"metadata":{
        "uid": volume.uid(), "resourceVersion": volume.resource_version(),
        "ownerReferences": [],
        "labels": {
            "cma/home-managed-by": deployment,
            NATIVE_HOME_REQUEST_LABEL: digest_label
        },
        "annotations": {
            "cma/home-allocation": allocation, "cma/home-request-sha256": request_digest,
            NATIVE_HOME_ANNOTATION: encoded_origin
        }
    }});
    volumes
        .patch(name, &PatchParams::default(), &Patch::Merge(patch))
        .await
        .map_err(LifecycleError::Provider)
}
