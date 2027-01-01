//! Update replicas on an existing native pool with the original resource preconditions.

use kube::{
    api::{DynamicObject, Patch, PatchParams},
    Api, ResourceExt,
};
use serde_json::json;

use super::{
    management_status::native_pool_target,
    management_target_policy::{
        fenced_pool_patch_error_action, fenced_pool_target_action, pool_target_admission_allowed,
        pool_target_needs_patch, pool_target_recovery_matches, pool_target_uid_matches,
        FencedPoolPatchErrorAction, FencedPoolTargetAction,
    },
    model_verify::{verify, PoolVerificationError},
    v2_trace::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite},
};

pub use super::management_target_policy::POOL_OP_FENCE_ANNOTATION;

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

#[derive(Debug, PartialEq, Eq)]
pub enum FencedPoolObservationError {
    Superseded,
    InvalidFence,
    InvalidTarget,
}

#[derive(Debug, PartialEq, Eq)]
pub struct FencedPoolObservation {
    pub fence: Option<u64>,
    pub replicas: u32,
}

// formal: blocked — Observe the original pool in refusal order before preparing its update. | Kubernetes metadata, integer parsing and replica decoding | Apply the checked refusal before parsing a deleting object, and apply it again to the original parsed fence before decoding the replica target. Each stage returns its first error. | pool_management_target::pool_management_fenced::fenced_pool_observation_preserves_refusal_order_and_inputs
pub fn observe_fenced_pool_target(
    actual: &DynamicObject,
    held_fence: u64,
    trace: &mut PoolReconcileTrace,
) -> Result<FencedPoolObservation, FencedPoolObservationError> {
    let deleting = actual.metadata.deletion_timestamp.is_some();
    if let Some(refusal) = PoolWriteDecision::refusal(actual.uid(), deleting, held_fence, None) {
        trace.pool = Some(refusal);
        return Err(FencedPoolObservationError::Superseded);
    }
    let fence = actual
        .annotations()
        .get(POOL_OP_FENCE_ANNOTATION)
        .map(|raw| raw.parse::<u64>())
        .transpose()
        .map_err(|_| FencedPoolObservationError::InvalidFence)?;
    if let Some(refusal) = PoolWriteDecision::refusal(actual.uid(), false, held_fence, fence) {
        trace.pool = Some(refusal);
        return Err(FencedPoolObservationError::Superseded);
    }
    let replicas = native_pool_target(actual).ok_or(FencedPoolObservationError::InvalidTarget)?;
    Ok(FencedPoolObservation { fence, replicas })
}

#[derive(Debug)]
pub enum FencedPoolPatchError {
    PreconditionFailed,
    Provider(kube::Error),
    Replaced,
    Verification(PoolVerificationError),
}

// formal: blocked — Send a fenced PATCH for the original live or cached pool. | Kubernetes PATCH status and typed model verification | Record the attempt before dispatch, pass the original status and cache retry bit into the failure rule, and verify an acknowledged reply before recording Written. Both provider result paths return independently. | pool_management_target::pool_management_fenced::fenced_reconcile_patch_checks_provider_reply_before_recording_written
pub async fn reconcile_fenced_pool_patch(
    api: &Api<DynamicObject>,
    original: &DynamicObject,
    desired: &DynamicObject,
    fence: u64,
    replicas: u32,
    trace: &mut PoolReconcileTrace,
    can_reread: bool,
) -> Result<Option<DynamicObject>, FencedPoolPatchError> {
    let expected_uid = original.metadata.uid.as_deref();
    trace.writes_attempted.push(ProviderWrite::PoolPatch);
    let updated = match patch_fenced_pool_target(
        api,
        &original.name_any(),
        expected_uid,
        original.metadata.resource_version.as_deref(),
        fence,
        replicas,
    )
    .await
    {
        Ok(updated) => updated,
        Err(error) => {
            let status = match &error {
                kube::Error::Api(status) => Some(status.code),
                _ => None,
            };
            return match fenced_pool_patch_error_action(status, can_reread) {
                FencedPoolPatchErrorAction::Reread => Ok(None),
                FencedPoolPatchErrorAction::PreconditionFailed => {
                    Err(FencedPoolPatchError::PreconditionFailed)
                }
                FencedPoolPatchErrorAction::ProviderError => {
                    Err(FencedPoolPatchError::Provider(error))
                }
            };
        }
    };
    if !pool_target_uid_matches(expected_uid, updated.metadata.uid.as_deref()) {
        return Err(FencedPoolPatchError::Replaced);
    }
    verify(&updated, desired).map_err(FencedPoolPatchError::Verification)?;
    trace.pool = Some(PoolWriteDecision::Written {
        pool_uid: updated.uid(),
    });
    Ok(Some(updated))
}

#[derive(Debug)]
pub enum FencedPoolReconcileError<E> {
    Observation(FencedPoolObservationError),
    Render(E),
    Verification(PoolVerificationError),
    Patch(FencedPoolPatchError),
    Reread(kube::Error),
    Missing,
}

// formal: blocked — Reconcile the original pool with one possible transition from cached to live. | Kubernetes GET/PATCH and the original Layer 3 baseline renderer | Verify the rendered baseline before applying the checked target action. A cached retry clears the original retry permission before reading the same name. Propagate the first observation, render, verification or provider error. | pool_management_target::pool_management_fenced::fenced_pool_reconcile_requalifies_the_named_reread
pub async fn reconcile_existing_fenced_pool<E>(
    api: &Api<DynamicObject>,
    mut actual: DynamicObject,
    desired: &DynamicObject,
    fence: u64,
    replicas: u32,
    trace: &mut PoolReconcileTrace,
    mut can_reread: bool,
    render_baseline: impl Fn(u32) -> Result<DynamicObject, E>,
) -> Result<DynamicObject, FencedPoolReconcileError<E>> {
    loop {
        let observed = observe_fenced_pool_target(&actual, fence, trace)
            .map_err(FencedPoolReconcileError::Observation)?;
        let baseline =
            render_baseline(observed.replicas).map_err(FencedPoolReconcileError::Render)?;
        verify(&actual, &baseline).map_err(FencedPoolReconcileError::Verification)?;

        let name = actual.name_any();
        match fenced_pool_target_action(
            observed.replicas,
            replicas,
            observed.fence,
            fence,
            can_reread,
        ) {
            FencedPoolTargetAction::Reread => {}
            FencedPoolTargetAction::Keep => {
                trace.pool = Some(PoolWriteDecision::Unchanged {
                    pool_uid: actual.uid(),
                });
                return Ok(actual);
            }
            FencedPoolTargetAction::Patch => {
                let patched = reconcile_fenced_pool_patch(
                    api, &actual, desired, fence, replicas, trace, can_reread,
                )
                .await
                .map_err(FencedPoolReconcileError::Patch)?;
                if let Some(updated) = patched {
                    return Ok(updated);
                }
            }
        }

        can_reread = false;
        actual = api
            .get_opt(&name)
            .await
            .map_err(FencedPoolReconcileError::Reread)?
            .ok_or(FencedPoolReconcileError::Missing)?;
    }
}
