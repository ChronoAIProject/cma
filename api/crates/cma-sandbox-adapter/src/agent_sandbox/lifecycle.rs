//! Provider Sandbox discovery, exact writes and finality observation.
use std::{future::Future, time::Duration};

use k8s_openapi::{
    api::core::v1::PersistentVolumeClaim, apimachinery::pkg::apis::meta::v1::APIResourceList,
};
use kube::{
    api::{
        DeleteParams, DynamicObject, Patch, PatchParams, PostParams, Preconditions,
        PropagationPolicy,
    },
    Api, ResourceExt,
};
use serde_json::json;

use super::{
    lifecycle_policy::{
        admitted_metadata_matches, lifecycle_annotations_match, lifecycle_required_resources_present,
        lifecycle_create_response, lifecycle_member_exists, lifecycle_missing_delete,
        lifecycle_mode, lifecycle_named_create, LifecycleCreatePlan, LifecyclePostResult,
    },
    observation::refresh_delay,
    pool::cleanup_inventory_policy::cleanup_absence_version,
};

#[derive(Debug)]
pub enum LifecycleError {
    Provider(kube::Error),
    Rejected(&'static str),
    Unavailable(&'static str),
    Wire(cma_runtime_wire::runtime_failure::WireValueError),
}

// formal: no decision — Carry the fixed provider lifecycle rejection text.
fn rejected(detail: &'static str) -> LifecycleError {
    LifecycleError::Rejected(detail)
}

// formal: no decision — Carry the fixed provider lifecycle temporary failure.
fn unavailable(detail: &'static str) -> LifecycleError {
    LifecycleError::Unavailable(detail)
}

// formal: blocked — Qualify the original API group discoveries in their original order. | Kubernetes APIResourceList and bounded discovery reads | Verify Sandbox discovery before reading the extensions registration. | native_lifecycle::lifecycle_discovery_requires_every_original_resource
pub async fn preflight<E: From<LifecycleError>>(
    version: impl Future<Output = Result<(), E>>,
    core: impl Future<Output = Result<APIResourceList, E>>,
    extensions: impl Future<Output = Result<APIResourceList, E>>,
) -> Result<(), E> {
    version.await?;
    let core = core.await?;
    let resources: Vec<_> = core.resources.iter().map(|resource| resource.name.as_str()).collect();
    if !lifecycle_required_resources_present(&resources, &["sandboxes"]) {
        return Err(unavailable("agents.x-k8s.io/v1beta1 sandboxes CRD missing").into());
    }
    let extensions = extensions.await?;
    let resources: Vec<_> = extensions.resources.iter().map(|resource| resource.name.as_str()).collect();
    if !lifecycle_required_resources_present(&resources, &["sandboxclaims", "sandboxwarmpools"]) {
        return Err(
            unavailable("extensions.agents.x-k8s.io/v1beta1 warm pool CRDs missing").into(),
        );
    }
    Ok(())
}

// formal: blocked — Resolve the original ordered PVC authorities and return the first native member rendering. | Kubernetes named PVC GET and Layer 3 typed origin | Check each legacy volume in order and render against only the first native volume. | agent_sandbox::http_tests::pvc_mount_requires_the_exact_admitted_uid_even_with_identical_labels
pub async fn resolve_desired<E, Origin, ReadOrigin, RenderMember>(
    claims: &Api<PersistentVolumeClaim>,
    desired: DynamicObject,
    volumes: &[crate::provider_volumes::ProviderVolume],
    mut native_origin: impl FnMut(PersistentVolumeClaim) -> ReadOrigin,
    render_member: impl FnOnce(Origin) -> RenderMember,
    verify_legacy: impl Fn(&PersistentVolumeClaim) -> Result<(), E>,
) -> Result<(DynamicObject, Option<DynamicObject>), E>
where
    E: From<LifecycleError>,
    ReadOrigin: Future<Output = Result<(PersistentVolumeClaim, Option<Origin>), E>>,
    RenderMember: Future<Output = Result<(DynamicObject, Option<DynamicObject>), E>>,
{
    for volume in volumes {
        let claim = claims
            .get(&volume.pvc.claim_name)
            .await
            .map_err(LifecycleError::Provider)?;
        let (claim, origin) = native_origin(claim).await?;
        if let Some(origin) = origin {
            return render_member(origin).await;
        }
        verify_legacy(&claim)?;
    }
    Ok((desired, None))
}

// formal: blocked — Compare the exact admitted metadata and submitted spec after the existing typed origin check. | Kubernetes metadata and Serde Object trees | Keep the spec stamp separate, ignore only funding shutdown fields while checking immutable spec, and verify affinity before containment. | agent_sandbox::http_tests::lost_create_response_recovers_same_uid_and_changed_spec_is_refused
pub fn validate_admitted<E: From<LifecycleError>>(
    actual: &DynamicObject,
    desired: &DynamicObject,
    upgrade_annotation: &str,
    spec_annotation: &str,
    spec_matches: impl FnOnce() -> Result<bool, E>,
    verify_affinity: impl FnOnce(&mut serde_json::Value) -> Result<(), E>,
    contains_spec: impl FnOnce(&serde_json::Value, &serde_json::Value) -> bool,
    drift: impl FnOnce() -> E,
) -> Result<(), E> {
    let observed = actual.annotations();
    let expected = desired.annotations();
    if !admitted_metadata_matches(
        &actual.name_any(),
        &desired.name_any(),
        actual.metadata.deletion_timestamp.is_some(),
        observed.get(upgrade_annotation).map(String::as_str),
        expected.get(upgrade_annotation).map(String::as_str),
    ) {
        return Err(rejected("Sandbox identity conflicts with its creation request").into());
    }
    let values: Vec<_> = expected.iter().map(|(key, value)| (
        key.as_str(), observed.get(key).map(String::as_str), value.as_str(),
    )).collect();
    if !lifecycle_annotations_match(&values, spec_annotation) || !spec_matches()?
    {
        return Err(rejected("Sandbox identity conflicts with its creation request").into());
    }
    let mut admitted = desired.data["spec"].clone();
    // Funding expiry changes independently of the immutable runtime spec.
    if let Some(object) = admitted.as_object_mut() {
        object.remove("shutdownTime");
        object.remove("shutdownPolicy");
    }
    verify_affinity(&mut admitted)?;
    if !contains_spec(&actual.data["spec"], &admitted) {
        return Err(drift());
    }
    Ok(())
}

// formal: blocked — Adopt the exact named Sandbox after a successful POST or a qualified reread. | Kubernetes GET and POST | Keep the original POST error when the subsequent GET observes absence. | native_lifecycle::named_create_keeps_receipt_and_readback_distinct
pub async fn create_or_observe(
    sandboxes: &Api<DynamicObject>,
    desired: &DynamicObject,
) -> Result<DynamicObject, LifecycleError> {
    create_named(sandboxes, desired, false).await
}

// formal: blocked — Require the original exact successful Create response for a new receipt. | Kubernetes optional named GET and create | Refuse an existing object without a new POST, and preserve transport loss. | native_lifecycle::named_create_keeps_receipt_and_readback_distinct
pub async fn create_receipted(
    sandboxes: &Api<DynamicObject>,
    desired: &DynamicObject,
) -> Result<DynamicObject, LifecycleError> {
    create_named(sandboxes, desired, true).await
}

// formal: blocked — Perform the qualified named Kubernetes Create action and preserve its provider error. | Kubernetes optional GET and POST | Only ordinary Create may read back the original name after a failed POST. | native_lifecycle::named_create_keeps_receipt_and_readback_distinct
async fn create_named(
    sandboxes: &Api<DynamicObject>,
    desired: &DynamicObject,
    receipted: bool,
) -> Result<DynamicObject, LifecycleError> {
    let name = desired.name_any();
    let observed = sandboxes
        .get_opt(&name)
        .await
        .map_err(LifecycleError::Provider)?;
    match lifecycle_named_create(observed, receipted) {
        LifecycleCreatePlan::Reuse(object) => return Ok(object),
        LifecycleCreatePlan::ExistingRefusal => {
            return Err(rejected(
                "existing Sandbox cannot acquire a new creation receipt",
            ))
        }
        LifecycleCreatePlan::Post => {}
    }
    let reply = sandboxes.create(&PostParams::default(), desired).await;
    match lifecycle_create_response(reply, receipted) {
        LifecyclePostResult::Applied(object) => Ok(object),
        LifecyclePostResult::Failed(error) => Err(LifecycleError::Provider(error)),
        LifecyclePostResult::ReadOriginal(error) => sandboxes
            .get_opt(&name)
            .await
            .map_err(LifecycleError::Provider)?
            .ok_or(LifecycleError::Provider(error)),
    }
}

// formal: blocked — Change the original member mode with its observed UID and version. | Kubernetes merge patch and existing owner qualification | Compare the exact returned UID only after provider ownership. | agent_sandbox::http_tests::suspend_and_delete_send_exact_uid_version_and_foreground_policy
pub async fn set_suspended<E: From<LifecycleError>>(
    sandboxes: &Api<DynamicObject>,
    member: impl Future<Output = Result<Option<DynamicObject>, E>>,
    suspended: bool,
    owned: impl FnOnce(&DynamicObject) -> Result<(), E>,
) -> Result<(), E> {
    let object = member
        .await?
        .ok_or_else(|| unavailable("Sandbox no longer exists"))?;
    let patch = json!({"metadata":{"uid":object.uid(),"resourceVersion":object.resource_version()},
        "spec":{"operatingMode":lifecycle_mode(suspended)}});
    let updated = sandboxes
        .patch(
            &object.name_any(),
            &PatchParams::default(),
            &Patch::Merge(patch),
        )
        .await
        .map_err(LifecycleError::Provider)?;
    owned(&updated)?;
    if !super::assignment_policy::assignment_label_matches(
        updated.uid().as_deref(),
        object.uid().as_deref(),
    ) {
        return Err(rejected("Sandbox UID changed during update").into());
    }
    Ok(())
}

// formal: blocked — Delete the original named Sandbox in the same native Claim order. | Kubernetes foreground DELETE and typed retained callbacks | Ignore only a definitive provider 404, then require both retained absences. | agent_sandbox::http_tests::suspend_and_delete_send_exact_uid_version_and_foreground_policy
pub async fn delete_observed<E, Origin, ReadOrigin, DeleteClaim, WaitClaim>(
    sandboxes: &Api<DynamicObject>,
    object: Option<DynamicObject>,
    read_origin: impl FnOnce(Option<DynamicObject>) -> ReadOrigin,
    delete_claim: impl FnOnce(Origin) -> DeleteClaim,
    wait_member: impl Future<Output = Result<(), E>>,
    wait_claim: impl FnOnce(Origin) -> WaitClaim,
) -> Result<(), E>
where
    E: From<LifecycleError>,
    ReadOrigin: Future<Output = Result<(Option<DynamicObject>, Option<Origin>), E>>,
    DeleteClaim: Future<Output = Result<Origin, E>>,
    WaitClaim: Future<Output = Result<(), E>>,
{
    let (object, origin) = read_origin(object).await?;
    let origin = match origin {
        Some(origin) => Some(delete_claim(origin).await?),
        None => None,
    };
    if let Some(object) = object {
        match sandboxes
            .delete(&object.name_any(), &delete_parameters(&object))
            .await
        {
            Ok(_) => {}
            Err(kube::Error::Api(error)) if lifecycle_missing_delete(error.code) => {}
            Err(error) => return Err(LifecycleError::Provider(error).into()),
        }
    }
    // The same PV may still have a writer after its Sandbox CRD disappeared.
    wait_member.await?;
    if let Some(origin) = origin {
        wait_claim(origin).await?;
    }
    Ok(())
}

// formal: blocked — Send a foreground delete and digest exactly the original successful result. | Kubernetes DELETE response and Runtime Wire digest | Accept either original provider success payload while preserving missing or refused replies. | native_lifecycle::receipted_delete_keeps_provider_preconditions_and_response
pub async fn delete_receipted(
    sandboxes: &Api<DynamicObject>,
    object: &DynamicObject,
) -> Result<String, LifecycleError> {
    let response = sandboxes
        .delete(&object.name_any(), &delete_parameters(object))
        .await
        .map_err(LifecycleError::Provider)?;
    response
        .either(
            |value| cma_runtime_wire::provider_finality::provider_request_digest(&value),
            |value| cma_runtime_wire::provider_finality::provider_request_digest(&value),
        )
        .map_err(LifecycleError::Wire)
}

// formal: blocked — Wait for the same Sandbox UID and all original Pod writers to disappear. | Kubernetes GET, original Pod watcher and Tokio elapsed time | Query Pods only after the original UID is absent and keep the established shallow observation schedule. | agent_sandbox::http_tests::deletion_observes_original_crd_uid_even_when_its_management_label_changes
pub async fn wait_absent<E, ReadAbsence>(
    sandboxes: &Api<DynamicObject>,
    name: &str,
    uid: &str,
    mut pod_absence: impl FnMut() -> ReadAbsence,
) -> Result<(String, String), E>
where
    E: From<LifecycleError>,
    ReadAbsence: Future<Output = Result<Option<String>, E>>,
{
    tokio::time::timeout(Duration::from_secs(120), async {
        let started = tokio::time::Instant::now();
        loop {
            let observed = sandboxes
                .get_opt(name)
                .await
                .map_err(LifecycleError::Provider)?;
            let original_uid = observed
                .as_ref()
                .and_then(|object| object.metadata.uid.as_deref());
            if !lifecycle_member_exists(original_uid, uid) {
                if let Some(pod_version) = pod_absence().await? {
                    let version = observed
                        .as_ref()
                        .and_then(|object| object.metadata.resource_version.as_deref());
                    return Ok((cleanup_absence_version(version).to_owned(), pod_version));
                }
            }
            tokio::time::sleep(refresh_delay(started.elapsed())).await;
        }
    })
    .await
    .map_err(|_| unavailable("Sandbox deletion remains pending"))?
}

// formal: blocked — Bind foreground deletion to the exact observed UID and resource version. | Kubernetes DeleteParams | Propagate raw optional provider fields in their original slots. | native_lifecycle::receipted_delete_keeps_provider_preconditions_and_response
pub fn delete_parameters(object: &DynamicObject) -> DeleteParams {
    DeleteParams {
        propagation_policy: Some(PropagationPolicy::Foreground),
        preconditions: Some(Preconditions {
            uid: object.uid(),
            resource_version: object.resource_version(),
        }),
        ..Default::default()
    }
}
