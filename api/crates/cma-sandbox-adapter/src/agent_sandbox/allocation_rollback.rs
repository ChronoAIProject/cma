//! Native provider observations for a fenced numbered Create rollback.

use k8s_openapi::api::core::v1::Pod;
use kube::{
    api::{DeleteParams, DynamicObject},
    Api, ResourceExt,
};

use super::{
    allocation_rollback_policy::{
        rollback_controller_scope_matches, rollback_pod_closes_absence, rollback_pod_owner_matches,
        rollback_requires_delete, rollback_tolerates_delete_code,
    },
    pods,
    pool::cleanup_inventory_policy::cleanup_absence_version,
};

// formal: blocked — Inspect the retained subject and generation annotations on the original controller. | Kubernetes metadata and generation encoding | Pass the original stored strings and canonical decimal generation into the exact identity rule. | native_allocation_rollback::rollback_observations_keep_original_scope_and_identity
pub fn observed_controller_scope(
    object: &DynamicObject,
    sandbox_id: &str,
    generation: u64,
) -> bool {
    let annotations = object.annotations();
    rollback_controller_scope_matches(
        annotations.get("cma/sandbox").map(String::as_str),
        annotations
            .get("cma/runtime-generation")
            .map(String::as_str),
        sandbox_id,
        &generation.to_string(),
    )
}

// formal: blocked — Delete only the original observed controller if the provider has not begun deletion. | Kubernetes DELETE and original immutable preconditions | Use the supplied original foreground parameters and accept only a Kubernetes 404 as prior absence. | native_allocation_rollback::rollback_deletes_only_the_one_observed_controller
pub async fn delete_observed_controller(
    controllers: &Api<DynamicObject>,
    name: &str,
    object: &DynamicObject,
    parameters: impl FnOnce(&DynamicObject) -> DeleteParams,
) -> kube::Result<()> {
    if !rollback_requires_delete(object.metadata.deletion_timestamp.is_some()) {
        return Ok(());
    }
    match controllers.delete(name, &parameters(object)).await {
        Ok(_) => Ok(()),
        Err(kube::Error::Api(error)) if rollback_tolerates_delete_code(error.code) => Ok(()),
        Err(error) => Err(error),
    }
}

// formal: blocked — Qualify absence from the exact controller GET. | Kubernetes GET | Missing gives the existing absent-GET witness and provider errors propagate. | native_allocation_rollback::rollback_observations_keep_original_scope_and_identity
pub async fn controller_absence_version(
    controllers: &Api<DynamicObject>,
    name: &str,
) -> kube::Result<Option<String>> {
    controllers
        .get_opt(name)
        .await
        .map(|actual| actual.is_none().then(|| "absent-get".into()))
}

// formal: blocked — Determine whether the exact named Pod blocks refused-allocation finality. | Kubernetes GET and native owner metadata | Preserve namespace, generated tracking label, direct name and owner matching and the original version witness. | native_allocation_rollback::rollback_pod_read_does_not_prove_absence_when_related
pub async fn refused_pod_absence_version(
    pods: &Api<Pod>,
    name: &str,
    namespace: &str,
) -> kube::Result<Option<String>> {
    let actual = pods.get_opt(name).await?;
    let tracking = pods::name_hash(name);
    if let Some(pod) = &actual {
        if rollback_pod_closes_absence(
            pod.metadata.namespace.as_deref(),
            namespace,
            &pod.name_any(),
            name,
            pod.labels().get(pods::TRACKING_LABEL).map(String::as_str),
            &tracking,
        ) || pod
            .metadata
            .owner_references
            .iter()
            .flatten()
            .any(|owner| rollback_pod_owner_matches(&owner.kind, &owner.name, name))
        {
            return Ok(None);
        }
    }
    Ok(Some(
        cleanup_absence_version(
            actual
                .as_ref()
                .and_then(|pod| pod.metadata.resource_version.as_deref()),
        )
        .to_owned(),
    ))
}
