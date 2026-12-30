use crate::{NativeOwnerReference, NATIVE_POOL_API_VERSION};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_watch_spec.rs");

// Rule — Every initial Pod row identifies a named object with a UID in the watched namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_pod_metadata_rule(namespace, watched_namespace, uid, name)))]
pub fn cleanup_pod_metadata_complete(
    namespace: Option<&str>,
    watched_namespace: &str,
    uid: Option<&str>,
    name: &str,
) -> bool {
    namespace == Some(watched_namespace)
        && matches!(uid, Some(uid) if !uid.is_empty())
        && !name.is_empty()
}

// Rule — Only the initial-events-end marker with an affirmative resource version completes the initial watch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_watch_end_rule(marker, version)))]
pub fn cleanup_watch_initial_end(marker: Option<&str>, version: &str) -> bool {
    marker == Some("true") && !version.is_empty() && version != "0"
}

// Rule — Claim UID, a SandboxClaim with the same name, or retained member UID is enough to keep a Pod pending.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_pod_owner_rule(kind, name, uid, claim_name, claim_uid, retained_member)))]
pub fn cleanup_pod_owner_matches(
    kind: &str,
    name: &str,
    uid: &str,
    claim_name: &str,
    claim_uid: &str,
    retained_member: bool,
) -> bool {
    uid == claim_uid || (kind == "SandboxClaim" && name == claim_name) || retained_member
}

// Rule — Orphan evidence applies only to an exact sole Sandbox controller and affirmative cold or warm provenance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_pod_orphan_rule(owner_count, controller, pod_name, owner_name, foreign_cold, foreign_pool)))]
pub fn cleanup_pod_orphan_is_foreign(
    owner_count: usize,
    controller: Option<bool>,
    pod_name: &str,
    owner_name: &str,
    foreign_cold: bool,
    foreign_pool: bool,
) -> bool {
    owner_count == 1
        && controller == Some(true)
        && pod_name == owner_name
        && (foreign_cold || foreign_pool)
}

// Rule — Cold Claim suffixes and pool configuration labels use an exact number of lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_provenance_hex_rule(value.spec_bytes(), size)))]
pub fn cleanup_provenance_hex(value: &str, size: usize) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == size
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == cleanup_provenance_hex_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
}

// Rule — A live parent anchors the Pod reference only at the requested namespace, name and UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_parent_anchor_rule(namespace, name, uid, expected_namespace, expected_name, expected_uid)))]
pub fn cleanup_parent_anchor_matches(
    namespace: Option<&str>,
    name: &str,
    uid: Option<&str>,
    expected_namespace: &str,
    expected_name: &str,
    expected_uid: &str,
) -> bool {
    namespace == Some(expected_namespace) && name == expected_name && uid == Some(expected_uid)
}

// Rule — A live parent must have one native Claim or WarmPool controller with valid identities distinct from the retained Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_parent_controller_rule(controller, valid_ids, claim_name, claim_uid)))]
pub fn cleanup_parent_controller_is_foreign(
    controller: Option<NativeOwnerReference<'_>>,
    valid_ids: bool,
    claim_name: &str,
    claim_uid: &str,
) -> bool {
    let Some(owner) = controller else {
        return false;
    };
    owner.controller == Some(true)
        && owner.api_version == NATIVE_POOL_API_VERSION
        && (owner.kind == "SandboxClaim" || owner.kind == "SandboxWarmPool")
        && valid_ids
        && owner.name != claim_name
        && owner.uid != claim_uid
}
