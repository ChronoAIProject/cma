//! Exact provider reads and CAS publication for an assigned native pool runtime.
use std::future::Future;

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde_json::json;

use super::{
    runtime_admission_policy::{
        retirement_origin_matches, runtime_admission_annotations_allowed,
        runtime_admission_mode_allowed, runtime_admission_owner_allowed,
    },
    NATIVE_HOME_ANNOTATION, OWNER_LABEL,
};
use crate::agent_sandbox::{
    assignment_policy::assignment_label_matches, lifecycle::LifecycleError,
    provision_timing::ProvisionTiming,
};

// formal: blocked — Use the original member annotation or the original named PVC after member absence. | Kubernetes optional GET, Serde and exact typed retained origin | Qualify the PVC before selecting its original origin, then check Sandbox name and UID before the member proof. | agent_sandbox::pool::runtime_tests::runtime_retirement_deletes_claim_before_member_and_recovers_lost_delete_responses
pub async fn retirement_origin<E: From<LifecycleError>, Origin>(
    claims: &Api<PersistentVolumeClaim>,
    name: &str,
    uid: &str,
    actual: Option<&DynamicObject>,
    decode: impl Fn(&str) -> Result<Origin, E>,
    verify_volume: impl FnOnce(&Origin, &PersistentVolumeClaim) -> Result<(), E>,
    qualify_origin: impl FnOnce(&Origin) -> Result<(&str, Option<&str>), E>,
    qualify_member: impl FnOnce(&DynamicObject, &Origin) -> Result<(), E>,
) -> Result<Option<Origin>, E> {
    let encoded = if let Some(actual) = actual {
        actual.annotations().get(NATIVE_HOME_ANNOTATION).cloned()
    } else {
        let Some(volume) = claims
            .get_opt(&format!("home-{name}"))
            .await
            .map_err(LifecycleError::Provider)?
        else {
            return Ok(None);
        };
        let Some(encoded) = volume.annotations().get(NATIVE_HOME_ANNOTATION) else {
            return Ok(None);
        };
        let origin = decode(encoded)?;
        verify_volume(&origin, &volume)?;
        Some(encoded.clone())
    };
    let Some(encoded) = encoded else {
        return Ok(None);
    };
    let origin = decode(&encoded)?;
    let (observed_uid, observed_name) = qualify_origin(&origin)?;
    if !retirement_origin_matches(observed_uid, observed_name, uid, name) {
        return Err(LifecycleError::Rejected(
            "native retirement origin belongs to another Sandbox",
        )
        .into());
    }
    if let Some(actual) = actual {
        let mut observed = actual.clone();
        observed.metadata.deletion_timestamp = None;
        qualify_member(&observed, &origin)?;
    }
    Ok(Some(origin))
}

// formal: blocked — Reuse an exact documented admission or publish with the original member's UID and version. | Kubernetes CAS, exact claim proof and complete provider object | Validate the existing authority and original ready observation, and require the same returned member after publication. | agent_sandbox::pool::runtime_tests::runtime_admission_replays_lost_metadata_write_and_keeps_warm_pod_template
pub async fn publish_runtime<E, Runtime>(
    sandboxes: &Api<DynamicObject>,
    name: &str,
    actual: &DynamicObject,
    desired: &DynamicObject,
    deployment: &str,
    request_annotations: &std::collections::BTreeMap<String, String>,
    runtime_request_key: &str,
    spec_key: &str,
    native: bool,
    funded: bool,
    ready: impl FnOnce(&DynamicObject) -> bool,
    startup_failure: impl Future<Output = E>,
    qualify_member: impl FnOnce(&DynamicObject) -> Result<(), E>,
    matches: impl FnOnce(&DynamicObject, &DynamicObject) -> Result<(), E>,
    handle: impl FnOnce(&DynamicObject) -> Result<Runtime, E>,
    timing: &mut ProvisionTiming,
) -> Result<Runtime, E>
where
    E: From<LifecycleError>,
{
    if actual.annotations().contains_key(runtime_request_key) {
        matches(actual, desired)?;
        return handle(actual);
    }
    if !ready(actual) {
        return Err(startup_failure.await);
    }
    if !runtime_admission_owner_allowed(
        actual.labels().get(OWNER_LABEL).map(String::as_str),
        deployment,
    ) {
        return Err(
            LifecycleError::Rejected("native pool member already has runtime authority").into(),
        );
    }
    let values: Vec<_> = request_annotations.iter().map(|(key, value)| (
        key.as_str(), value.as_str(), actual.annotations().get(key).map(String::as_str),
    )).collect();
    if !runtime_admission_annotations_allowed(&values, native) || !runtime_admission_mode_allowed(
        actual.annotations().contains_key(spec_key),
        actual.data["spec"]["operatingMode"].as_str(),
    ) {
        return Err(
            LifecycleError::Rejected("native pool member already has runtime authority").into(),
        );
    }
    let mut patch = json!({"metadata":{"uid":actual.uid(),"resourceVersion":actual.resource_version(),
        "labels":{OWNER_LABEL:deployment},"annotations":desired.annotations()}});
    if funded {
        patch["spec"] =
            json!({"shutdownTime":desired.data["spec"]["shutdownTime"],"shutdownPolicy":"Retain"});
    }
    timing.completed("admission_render_validate");
    let updated = sandboxes
        .patch(name, &PatchParams::default(), &Patch::Merge(patch))
        .await
        .map_err(LifecycleError::Provider)?;
    timing.completed("admission_publish");
    qualify_member(&updated)?;
    if !assignment_label_matches(
        updated.metadata.uid.as_deref(),
        actual.metadata.uid.as_deref(),
    ) {
        return Err(LifecycleError::Rejected("native Sandbox UID changed during admission").into());
    }
    matches(&updated, desired)?;
    handle(&updated)
}

// formal: blocked — Use only the first recorded PVC to discover an already persisted Home. | Kubernetes PVC GET and typed native origin and receipt | Preserve absent request and absent origin before any admission. | native_pool_runtime_admission::recorded_home_checks_only_the_original_first_volume
pub async fn provision_recorded_home<E, Origin, Home, Runtime, Qualify, Admit>(
    claims: &Api<PersistentVolumeClaim>,
    volumes: &[crate::provider_volumes::ProviderVolume],
    qualify: impl FnOnce(PersistentVolumeClaim) -> Qualify,
    admit_runtime: impl FnOnce(Origin, Home) -> Admit,
    timing: &mut ProvisionTiming,
) -> Result<Option<Runtime>, E>
where
    E: From<LifecycleError>,
    Qualify: Future<Output = Result<Option<(Origin, Home)>, E>>,
    Admit: Future<Output = Result<Runtime, E>>,
{
    let Some(first) = volumes.first() else {
        return Ok(None);
    };
    let volume = claims
        .get(&first.pvc.claim_name)
        .await
        .map_err(LifecycleError::Provider)?;
    let Some((origin, home)) = qualify(volume).await? else {
        return Ok(None);
    };
    timing.completed("persisted_home_origin");
    let runtime = admit_runtime(origin, home).await?;
    timing.completed("admit_pool_runtime");
    Ok(Some(runtime))
}
