use kube::api::{DeleteParams, Preconditions, PropagationPolicy};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fenced_delete_spec.rs");

/// Missing evidence for an identity-fenced Kubernetes deletion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeleteFenceRefusal {
    MissingUid,
    MissingResourceVersion,
}

/// Require both observed preconditions before requesting foreground deletion.
// formal: core — Require observed UID and resource version before constructing the delete. | kube projection | The kube request carries the selected pair as preconditions. | fenced_delete::delete_fence
pub fn fenced_delete_params(
    uid: Option<String>,
    resource_version: Option<String>,
) -> Result<DeleteParams, DeleteFenceRefusal> {
    let selected = delete_fence(uid, resource_version);
    let (uid, resource_version) = selected?;
    Ok(DeleteParams {
        propagation_policy: Some(PropagationPolicy::Foreground),
        preconditions: Some(Preconditions {
            uid: Some(uid),
            resource_version: Some(resource_version),
        }),
        ..DeleteParams::default()
    })
}

// Rule — Keep both observed values exactly, with missing UID taking precedence over missing resource version.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures delete_fence_rule(uid, resource_version, result),
))]
pub fn delete_fence(
    uid: Option<String>,
    resource_version: Option<String>,
) -> Result<(String, String), DeleteFenceRefusal> {
    let Some(uid) = uid else {
        return Err(DeleteFenceRefusal::MissingUid);
    };
    if uid.as_str().is_empty() {
        return Err(DeleteFenceRefusal::MissingUid);
    }
    let Some(resource_version) = resource_version else {
        return Err(DeleteFenceRefusal::MissingResourceVersion);
    };
    if resource_version.as_str().is_empty() {
        return Err(DeleteFenceRefusal::MissingResourceVersion);
    }
    Ok((uid, resource_version))
}
