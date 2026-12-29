#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retiring_pod_spec.rs");

/// Grace period for a shortened stop of an admitted retiring runtime Pod.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETIRING_POD_GRACE_SECONDS: u32 = 15;

/// The sole owner reference on an observed Kubernetes object.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeOwnerReference<'a> {
    pub controller: Option<bool>,
    pub api_version: &'a str,
    pub kind: &'a str,
    pub name: &'a str,
    pub uid: &'a str,
}

/// Match the observed Pod and its sole owner against the recorded member.
// Rule — Require the expected namespace and name and a sole exact Sandbox controller reference for the recorded member.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == retiring_pod_matches_rule(namespace, name, owner, member_namespace, member_name, member_uid),
))]
pub fn retiring_pod_matches(
    namespace: Option<&str>,
    name: &str,
    owner: Option<NativeOwnerReference<'_>>,
    member_namespace: &str,
    member_name: &str,
    member_uid: &str,
) -> bool {
    if namespace != Some(member_namespace) || name != member_name {
        return false;
    }
    let Some(owner) = owner else {
        return false;
    };
    owner.controller == Some(true)
        && owner.api_version == "agents.x-k8s.io/v1beta1"
        && owner.kind == "Sandbox"
        && owner.name == member_name
        && owner.uid == member_uid
}

/// Check whether an already terminating Pod can be stopped sooner.
// Rule — Require both the remaining time and the observed grace to exceed the shortened stop duration.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == retiring_stop_advances_rule(deadline_seconds, observed_at_seconds, grace_seconds),
))]
pub fn retiring_stop_advances(
    deadline_seconds: i64,
    observed_at_seconds: i64,
    grace_seconds: Option<i64>,
) -> bool {
    let Some(grace_seconds) = grace_seconds else {
        return false;
    };
    let remaining = i128::from(deadline_seconds) - i128::from(observed_at_seconds);
    remaining > i128::from(RETIRING_POD_GRACE_SECONDS)
        && grace_seconds > i64::from(RETIRING_POD_GRACE_SECONDS)
}
