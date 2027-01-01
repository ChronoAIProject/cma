//! Update replicas on an existing native pool with the original resource preconditions.

use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde_json::json;

use super::{
    management_status::native_pool_target,
    management_target_policy::{
        pool_target_admission_allowed, pool_target_needs_patch, pool_target_recovery_matches,
        pool_target_uid_matches,
    },
    model_verify::{verify, PoolVerificationError},
};

pub const POOL_OP_FENCE_ANNOTATION: &str = "cma/pool-op-fence";

#[derive(Debug)]
pub enum PoolTargetError {
    InvalidTarget,
    Retiring,
    Verification(PoolVerificationError),
    Provider(kube::Error),
    Replaced,
}

// formal: blocked — Read both original pool retirement markers by presence. | Kubernetes annotations | Use both keys even when their value is empty or false. | pool_management_target::pool_replica_updates_preserve_retirement_and_patch_preconditions
pub fn pool_retirement_markers(pool: &DynamicObject) -> (bool, bool) {
    let annotations = pool.annotations();
    (
        annotations.contains_key("cma/native-pool-retiring"),
        annotations.contains_key("cma/native-cold-pool-retiring"),
    )
}

// formal: blocked — Update only the original pool to the requested replica count. | Kubernetes get and patch, JSON replica fields and typed pool verification | Send the original UID and resource version, use the verified original readback after ambiguous delivery and preserve error order. | pool_management_target::pool_replica_updates_preserve_recovery_and_error_order
pub async fn apply_pool_target(
    pools: &Api<DynamicObject>,
    actual: DynamicObject,
    desired: &DynamicObject,
) -> Result<DynamicObject, PoolTargetError> {
    let original_replicas = native_pool_target(&actual).ok_or(PoolTargetError::InvalidTarget)?;
    let mut prior = desired.clone();
    prior.data["spec"]["replicas"] = json!(original_replicas);
    verify(&actual, &prior).map_err(PoolTargetError::Verification)?;
    let replicas = native_pool_target(desired).ok_or(PoolTargetError::InvalidTarget)?;
    if !pool_target_admission_allowed(replicas, pool_retirement_markers(&actual)) {
        return Err(PoolTargetError::Retiring);
    }
    if !pool_target_needs_patch(original_replicas, replicas) {
        return Ok(actual);
    }
    let uid = actual.metadata.uid.as_deref();
    let patch = json!({
        "metadata": {"uid": uid, "resourceVersion": actual.metadata.resource_version},
        "spec": {"replicas": desired.data["spec"]["replicas"]}
    });
    let response = pools
        .patch(
            &desired.name_any(),
            &PatchParams::default(),
            &Patch::Merge(patch),
        )
        .await;
    let updated = match response {
        Ok(updated) => updated,
        Err(error) => {
            let Some(recovered) = pools
                .get_opt(&actual.name_any())
                .await
                .map_err(PoolTargetError::Provider)?
            else {
                return Err(PoolTargetError::Provider(error));
            };
            let observed = recovered.metadata.uid.as_deref();
            let verified =
                pool_target_uid_matches(uid, observed).then(|| verify(&recovered, desired).is_ok());
            if !pool_target_recovery_matches(uid, observed, verified) {
                return Err(PoolTargetError::Provider(error));
            }
            recovered
        }
    };
    if !pool_target_uid_matches(uid, updated.metadata.uid.as_deref()) {
        return Err(PoolTargetError::Replaced);
    }
    verify(&updated, desired).map_err(PoolTargetError::Verification)?;
    if !pool_target_admission_allowed(replicas, pool_retirement_markers(&updated)) {
        return Err(PoolTargetError::Retiring);
    }
    Ok(updated)
}

// formal: blocked — Patch the named pool with its original UID and resource version. | Kubernetes merge PATCH and JSON payload | Publish the supplied fence and replica count on the same request, returning the exact provider result. | pool_management_target::pool_management_fenced::fenced_pool_patch_uses_original_preconditions
pub async fn patch_fenced_pool_target(
    pools: &Api<DynamicObject>,
    pool_name: &str,
    uid: Option<&str>,
    resource_version: Option<&str>,
    fence: u64,
    replicas: u32,
) -> Result<DynamicObject, kube::Error> {
    let patch = json!({
        "metadata": {
            "uid": uid,
            "resourceVersion": resource_version,
            "annotations": {POOL_OP_FENCE_ANNOTATION: fence.to_string()},
        },
        "spec": {"replicas": replicas},
    });
    pools
        .patch(pool_name, &PatchParams::default(), &Patch::Merge(patch))
        .await
}
