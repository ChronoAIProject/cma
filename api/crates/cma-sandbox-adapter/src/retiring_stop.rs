use kube::{
    api::{DeleteParams, DynamicObject},
    ResourceExt,
};

use crate::{
    fenced_delete_params, retiring_pod_matches, retiring_stop_advances, DeleteFenceRefusal,
    RetiringPodOwner, RETIRING_POD_GRACE_SECONDS,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retiring_stop_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetiringPodShape<'a> {
    pub runtime_name: Option<&'a str>,
    pub entrypoint: Option<&'a str>,
    pub runtime_lifecycle_hook: bool,
    pub share_process_namespace: bool,
    pub host_pid: bool,
    pub persistent_init_or_hook: bool,
    pub grace_seconds: Option<u64>,
}

// Rule — Only the standard runtime with its own PID namespace and no added shutdown work may shorten a longer grace period.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retiring_grace_allowed_rule(shape, expected_entrypoint)))]
pub fn retiring_grace_allowed(shape: RetiringPodShape<'_>, expected_entrypoint: &str) -> bool {
    shape.runtime_name == Some("runtime")
        && shape.entrypoint == Some(expected_entrypoint)
        && !shape.runtime_lifecycle_hook
        && !shape.share_process_namespace
        && !shape.host_pid
        && !shape.persistent_init_or_hook
        && match shape.grace_seconds {
            Some(grace) => grace > u64::from(RETIRING_POD_GRACE_SECONDS),
            None => false,
        }
}

/// Select a foreground delete for an exact retiring Pod with a longer stop deadline.
// formal: blocked — Project Kubernetes owner, runtime, clock and fence evidence and construct the exact delete only when authorized. | Kubernetes and clock boundary | Proved rules decide ownership, runtime shape, deadline and missing fence fields. The DynamicObject projection, clock call and request builder are covered at the public fake API boundary. | retiring_pod_http_replay_requires_owner_and_keeps_fence
pub fn retiring_pod_delete_params(
    pod: &DynamicObject,
    namespace: &str,
    member_name: &str,
    member_uid: &str,
    expected_entrypoint: &str,
    now_seconds: impl FnOnce() -> i64,
) -> Result<Option<DeleteParams>, DeleteFenceRefusal> {
    let owner = match pod.owner_references() {
        [owner] => Some(RetiringPodOwner {
            controller: owner.controller,
            api_version: &owner.api_version,
            kind: &owner.kind,
            name: &owner.name,
            uid: &owner.uid,
        }),
        _ => None,
    };
    if !retiring_pod_matches(
        pod.namespace().as_deref(),
        &pod.name_any(),
        owner,
        namespace,
        member_name,
        member_uid,
    ) {
        return Ok(None);
    }
    let spec = &pod.data["spec"];
    let runtime = match spec["containers"].as_array().map(Vec::as_slice) {
        Some([runtime]) => runtime,
        _ => return Ok(None),
    };
    let shape = RetiringPodShape {
        runtime_name: runtime["name"].as_str(),
        entrypoint: runtime
            .pointer("/command/0")
            .and_then(|value| value.as_str()),
        runtime_lifecycle_hook: !runtime["lifecycle"].is_null(),
        share_process_namespace: spec["shareProcessNamespace"] == true,
        host_pid: spec["hostPID"] == true,
        persistent_init_or_hook: spec["initContainers"].as_array().is_some_and(|containers| {
            containers.iter().any(|container| {
                container["restartPolicy"] == "Always" || !container["lifecycle"].is_null()
            })
        }),
        grace_seconds: spec["terminationGracePeriodSeconds"].as_u64(),
    };
    if !retiring_grace_allowed(shape, expected_entrypoint) {
        return Ok(None);
    }
    if let Some(deadline) = &pod.metadata.deletion_timestamp {
        if !retiring_stop_advances(
            deadline.0.as_second(),
            now_seconds(),
            pod.metadata.deletion_grace_period_seconds,
        ) {
            return Ok(None);
        }
    }
    let mut params = fenced_delete_params(pod.uid(), pod.resource_version())?;
    params.grace_period_seconds = Some(RETIRING_POD_GRACE_SECONDS);
    Ok(Some(params))
}
