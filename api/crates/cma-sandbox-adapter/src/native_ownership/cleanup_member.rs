use cma_runtime_wire::agent_sandbox::model::dns_label;

use crate::NATIVE_POOL_API_VERSION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_member_spec.rs");

// Sandbox resources use https://github.com/kubernetes-sigs/agent-sandbox/blob/main/api/v1beta1/groupversion_info.go#L32.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SANDBOX_API_VERSION: &str = "agents.x-k8s.io/v1beta1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedCleanupMember<'a> {
    pub namespace: Option<&'a str>,
    pub resource: Option<(&'a str, &'a str)>,
    pub name: &'a str,
    pub uid: Option<&'a str>,
    pub resource_version: Option<&'a str>,
    pub owners: &'a [NativeOwnerReference<'a>],
}

// Rule — Require a fenced Sandbox in the cleanup namespace with exactly the recorded Claim as its sole controller.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_member_owner_rule(observed, namespace, claim_name, claim_uid, result)))]
pub fn cleanup_member_owned(
    observed: ObservedCleanupMember<'_>,
    namespace: &str,
    claim_name: &str,
    claim_uid: &str,
) -> bool {
    let (Some((api_version, kind)), Some(uid), Some(version)) =
        (observed.resource, observed.uid, observed.resource_version)
    else {
        return false;
    };
    if observed.owners.len() != 1 {
        return false;
    }
    let owner = &observed.owners[0];
    observed.namespace == Some(namespace)
        && api_version == SANDBOX_API_VERSION
        && kind == "Sandbox"
        && dns_label(uid)
        && !version.is_empty()
        && dns_label(observed.name)
        && owner.api_version == NATIVE_POOL_API_VERSION
        && owner.kind == "SandboxClaim"
        && owner.uid == claim_uid
        && owner.name == claim_name
        && owner.controller == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupMemberAction {
    Replaced,
    AlreadyTerminating,
    Delete,
}

// Rule — Refuse a replaced member before allowing an already terminating member to skip deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_member_action_rule(observed_uid, retained_uid, deletion_timestamp, result)))]
pub fn cleanup_member_action<T>(
    observed_uid: Option<&str>,
    retained_uid: &str,
    deletion_timestamp: Option<&T>,
) -> CleanupMemberAction {
    if observed_uid != Some(retained_uid) {
        CleanupMemberAction::Replaced
    } else if deletion_timestamp.is_some() {
        CleanupMemberAction::AlreadyTerminating
    } else {
        CleanupMemberAction::Delete
    }
}

/// One owner reference on an observed Kubernetes object.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeOwnerReference<'a> {
    pub controller: Option<bool>,
    pub api_version: &'a str,
    pub kind: &'a str,
    pub name: &'a str,
    pub uid: &'a str,
}
