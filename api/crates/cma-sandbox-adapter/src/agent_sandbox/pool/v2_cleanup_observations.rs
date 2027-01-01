//! Original provider metadata used by aborted Claim cleanup.
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{
    api::{DeleteParams, DynamicObject, Preconditions, PropagationPolicy},
    Resource, ResourceExt,
};

use super::{
    v2_cleanup::AbortedClaimError,
    v2_cleanup_policy::{aborted_first_owner_ref, optional_uid_matches},
};

// formal: blocked — Require a nonempty observed UID for the named provider object. | Kubernetes metadata | Preserve the original per-kind diagnostic. | native_v2_cleanup::original_claim_is_checkpointed_before_delete
pub(super) fn require_uid(object: &DynamicObject, kind: &str) -> Result<String, AbortedClaimError> {
    object
        .uid()
        .filter(|uid| !uid.is_empty())
        .ok_or_else(|| AbortedClaimError::Rejected(format!("Kubernetes {kind} UID missing")))
}

// formal: blocked — Require the exact original typed PVC UID. | Kubernetes metadata | Keep the original empty and missing UID refusal. | native_v2_cleanup::original_claim_is_checkpointed_before_delete
pub(super) fn require_uid_pvc(pvc: &PersistentVolumeClaim) -> Result<String, AbortedClaimError> {
    pvc.uid().filter(|uid| !uid.is_empty()).ok_or_else(|| {
        AbortedClaimError::Rejected("Kubernetes PersistentVolumeClaim UID missing".into())
    })
}

// formal: blocked — Retain the original known UID or record a newly observed one. | Owned string checkpoint | Reject changed known identity, leave a matching slot and populate only when absent. | native_v2_cleanup::original_claim_is_checkpointed_before_delete
pub(super) fn merge_uid(
    slot: &mut Option<String>,
    observed: &str,
    kind: &str,
) -> Result<(), AbortedClaimError> {
    if !optional_uid_matches(slot.as_deref(), observed) {
        return Err(AbortedClaimError::Rejected(format!(
            "aborted {kind} UID mismatch"
        )));
    }
    if slot.is_none() {
        *slot = Some(observed.to_owned());
    }
    Ok(())
}

// formal: blocked — Select the first original matching owner with a nonempty UID. | Kubernetes owner-reference slice | Keep exact definition version, kind, name and original returned UID. | native_v2_cleanup::original_claim_is_checkpointed_before_delete
pub(super) fn owner_ref_uid<'a, K: Resource>(
    object: &'a K,
    api: &str,
    kind: &str,
    name: &str,
) -> Option<&'a str> {
    let owners = object.meta().owner_references.as_deref()?;
    let observations: Vec<_> = owners
        .iter()
        .map(|owner| {
            (
                owner.api_version.as_str(),
                owner.kind.as_str(),
                owner.name.as_str(),
                owner.uid.as_str(),
            )
        })
        .collect();
    let index = aborted_first_owner_ref(&observations, api, kind, name)?;
    Some(owners[index].uid.as_str())
}

pub(super) use owner_ref_uid as owner_ref_uid_pvc;

// formal: blocked — Preserve observed PVC UID and resourceVersion as foreground preconditions. | Kubernetes metadata and DeleteParams | Keep original UID validation before the version requirement. | native_v2_cleanup::original_claim_is_checkpointed_before_delete
pub(super) fn foreground_delete_params_pvc(
    pvc: &PersistentVolumeClaim,
) -> Result<DeleteParams, AbortedClaimError> {
    let uid = require_uid_pvc(pvc)?;
    let resource_version = pvc
        .resource_version()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AbortedClaimError::Rejected(
                "Kubernetes PVC resourceVersion missing for fenced delete".into(),
            )
        })?;
    Ok(DeleteParams {
        propagation_policy: Some(PropagationPolicy::Foreground),
        preconditions: Some(Preconditions {
            uid: Some(uid),
            resource_version: Some(resource_version),
        }),
        ..DeleteParams::default()
    })
}
