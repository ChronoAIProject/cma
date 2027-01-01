//! Edit the native Sandbox Pod template in its original JSON key order.

use std::{collections::BTreeMap, future::Future};

use cma_runtime_wire::provider_finality::provider_request_digest;
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, Api};
use serde::Serialize;
use serde_json::{json, Value};

use super::runtime_rendering_policy::{
    retained_runtime_mount_count_matches, retained_runtime_mount_matches,
    retained_runtime_mount_set_matches,
};
use super::{NATIVE_HOME_ANNOTATION, OWNER_LABEL};
use crate::agent_sandbox::{
    funding::{self, FundingError},
    lifecycle::LifecycleError,
    resume_placement::RUNTIME_REQUEST_ANNOTATION,
};
use crate::provider_volumes::ProviderVolume;

// formal: blocked — Read the original native Claim, PVC and member in parallel. | Kubernetes GET, tokio join and typed Home validation | Qualify Claim first, then PVC, then member before rendering. | native_runtime_rendering::provider_reads_preserve_authority_and_first_failure
pub async fn read_native_runtime<A, E, C>(
    claim: impl Future<Output = Result<C, E>>,
    volumes: &Api<PersistentVolumeClaim>,
    members: &Api<DynamicObject>,
    storage: &str,
    name: &str,
    attachment: impl FnOnce(&PersistentVolumeClaim) -> Result<A, E>,
    render: impl FnOnce(A, &DynamicObject) -> Result<DynamicObject, E>,
) -> Result<(DynamicObject, DynamicObject), E>
where
    E: From<LifecycleError>,
{
    // Independent provider reads preserve the Claim, volume and member validation order.
    let (claim, volume, member) = tokio::join!(claim, volumes.get(storage), members.get(name));
    claim?;
    let volume = volume.map_err(LifecycleError::Provider)?;
    let attachment = attachment(&volume)?;
    let member = member.map_err(LifecycleError::Provider)?;
    let desired = render(attachment, &member)?;
    Ok((desired, member))
}

// formal: blocked — Read legacy Home evidence after qualifying the original Claim. | Kubernetes GET and typed snapshot attachment | Resolve storage only after successful Claim observation, then render from the validated PVC. | native_runtime_rendering::provider_reads_preserve_authority_and_first_failure
pub async fn read_legacy_runtime<E, C>(
    claim: impl Future<Output = Result<C, E>>,
    volumes: &Api<PersistentVolumeClaim>,
    storage: impl FnOnce() -> Result<String, E>,
    render: impl FnOnce(&PersistentVolumeClaim) -> Result<DynamicObject, E>,
) -> Result<DynamicObject, E>
where
    E: From<LifecycleError>,
{
    claim.await?;
    let volume = volumes
        .get(&storage()?)
        .await
        .map_err(LifecycleError::Provider)?;
    render(&volume)
}

// formal: blocked — Compare the original ordered provider volume entries against the three retained mounts. | Rust slice destructuring and provider volume projection | Pass the exact length and each ordered mount comparison separately to the proved conjunction. | native_runtime_rendering::retained_runtime_mounts_preserve_order_and_claim
pub fn retained_runtime_mounts_match(
    volumes: &[ProviderVolume],
    home_path: &str,
    retained_claim: &str,
) -> bool {
    let [home, state, transfer, ..] = volumes else {
        return false;
    };
    let matches_mount = |volume: &ProviderVolume, name, path, sub_path| {
        retained_runtime_mount_matches(
            (
                &volume.name,
                &volume.mount_path,
                volume.sub_path.as_deref(),
                volume.read_only,
                &volume.pvc.claim_name,
            ),
            (name, path, sub_path, retained_claim),
        )
    };
    retained_runtime_mount_set_matches(
        retained_runtime_mount_count_matches(volumes.len(), 3),
        matches_mount(home, "cma-home", home_path, "home"),
        matches_mount(state, "cma-state", "/var/lib/cma-runtime", "state"),
        matches_mount(
            transfer,
            "cma-transfer",
            "/var/lib/cma-transfer",
            "transfer",
        ),
    )
}

// formal: blocked — Remove the first container's readiness probe if present. | Serde JSON object projection and order-preserving removal | Leave missing or non-object container data and all other keys alone. | native_runtime_rendering::resumed_template_keeps_other_fields_and_their_order
pub fn strip_readiness_probe(spec: &mut Value) {
    if let Some(container) = spec
        .pointer_mut("/podTemplate/spec/containers/0")
        .and_then(Value::as_object_mut)
    {
        container.shift_remove("readinessProbe");
    }
}

// formal: blocked — Remove initialization and the readiness probe from a resumed native VCT template. | Serde JSON index assignment and object edit | Preserve the existing order of writes and unrelated fields. | native_runtime_rendering::resumed_template_keeps_other_fields_and_their_order
pub fn strip_resumed_native_vct_spec(spec: &mut Value) {
    spec["podTemplate"]["spec"]["initContainers"] = json!([]);
    strip_readiness_probe(spec);
}

/// Preserve the original template hashes, immutable VCT and all policy fields.
// formal: blocked — Replace the original runtime and initializer image slots in order. | Serde JSON index and array projection | Require the runtime slot and allow an empty initializer array. | native_runtime_rendering::upgraded_image_keeps_exact_slots_and_first_error
pub fn replace_image(spec: &mut Value, image: &str) -> Result<(), LifecycleError> {
    let containers = spec["podTemplate"]["spec"]["containers"]
        .as_array_mut()
        .ok_or_else(|| LifecycleError::Rejected("native runtime template has no image slot"))?;
    let runtime = containers
        .iter_mut()
        .find(|c| c["name"] == "runtime")
        .ok_or_else(|| LifecycleError::Rejected("native runtime template image slot changed"))?;
    runtime["image"] = json!(image);

    let init_containers = spec["podTemplate"]["spec"]["initContainers"]
        .as_array_mut()
        .ok_or_else(|| LifecycleError::Rejected("native runtime template has no image slot"))?;
    if !init_containers.is_empty() {
        let init = init_containers
            .iter_mut()
            .find(|c| c["name"] == "initialize-home")
            .ok_or_else(|| {
                LifecycleError::Rejected("native runtime template image slot changed")
            })?;
        init["image"] = json!(image);
    }
    Ok(())
}

/// The exact template edit for the retained Home layout and generation.
pub enum RetainedRuntimeVolumeEdit {
    Legacy(Value),
    FreshNative,
    ResumedNative,
}

// formal: blocked — Apply the caller-selected Home template edit and optional proved upgrade. | Serde JSON index writes and container projection | Keep volume edits before image replacement and the Running mode. | native_runtime_rendering::upgraded_image_keeps_exact_slots_and_first_error
pub fn prepare_runtime_template(
    mut spec: Value,
    volume_edit: RetainedRuntimeVolumeEdit,
    replacement_image: Option<&str>,
) -> Result<Value, LifecycleError> {
    match volume_edit {
        RetainedRuntimeVolumeEdit::Legacy(volumes) => {
            spec["volumeClaimTemplates"] = json!([]);
            spec["podTemplate"]["spec"]["volumes"] = volumes;
        }
        RetainedRuntimeVolumeEdit::FreshNative => {}
        RetainedRuntimeVolumeEdit::ResumedNative => strip_resumed_native_vct_spec(&mut spec),
    }
    if let Some(image) = replacement_image {
        replace_image(&mut spec, image)?;
    }
    spec["operatingMode"] = json!("Running");
    Ok(spec)
}

/// Provider coordinates and original annotations for a retained runtime.
pub struct RetainedRuntimeMetadata<'a> {
    pub namespace: &'a str,
    pub deployment: &'a str,
    pub name: &'a str,
    pub origin: String,
    pub annotations: BTreeMap<String, String>,
    pub spec_annotation: &'a str,
}

// formal: blocked — Encode the supplied runtime on its original member. | Runtime Wire digest, funding clock and Serde JSON object encoding | Preserve the request digest, then the pre-funding spec digest, then deadline validation and object decoding. | native_runtime_rendering::retained_runtime_hashes_the_unfunded_template
pub fn render_runtime(
    mut spec: Value,
    request: &impl Serialize,
    mut metadata: RetainedRuntimeMetadata<'_>,
    funded_until: Option<u64>,
) -> Result<DynamicObject, LifecycleError> {
    metadata
        .annotations
        .insert(NATIVE_HOME_ANNOTATION.into(), metadata.origin);
    metadata.annotations.insert(
        RUNTIME_REQUEST_ANNOTATION.into(),
        provider_request_digest(request).map_err(LifecycleError::Wire)?,
    );
    metadata.annotations.insert(
        metadata.spec_annotation.into(),
        provider_request_digest(&spec).map_err(LifecycleError::Wire)?,
    );
    funding::apply(&mut spec, funded_until).map_err(|error| match error {
        FundingError::Rejected(detail) => LifecycleError::Rejected(detail),
        FundingError::Provider(error) => LifecycleError::Provider(error),
    })?;
    serde_json::from_value(json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":metadata.name,"namespace":metadata.namespace,
            "labels":{OWNER_LABEL:metadata.deployment},"annotations":metadata.annotations},"spec":spec}))
        .map_err(|_| LifecycleError::Rejected("invalid native runtime configuration"))
}
