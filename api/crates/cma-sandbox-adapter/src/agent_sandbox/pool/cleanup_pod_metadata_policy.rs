use crate::scheduling::{matches_edge, Edge};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_pod_metadata_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_bound_member_rule(assigned, name, home_recorded, result)))]
pub fn cleanup_bound_member(assigned: Option<&str>, name: &str, home_recorded: bool) -> bool {
    matches!(assigned, Some(assigned) if assigned == name) && home_recorded
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_bound_members_rule(assigned, members@, result)))]
pub fn cleanup_has_bound_member(assigned: Option<&str>, members: &[(&str, bool)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= members.len(), !cleanup_bound_members_prefix(assigned, members@, index as int),
        decreases members.len() - index,
    ))]
    while index < members.len() {
        let (name, recorded) = members[index];
        if cleanup_bound_member(assigned, name, recorded) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_pod_metadata_rule(namespace, expected, uid, name, result)))]
pub fn cleanup_pod_metadata_matches(
    namespace: Option<&str>,
    expected: &str,
    uid: Option<&str>,
    name: &str,
) -> bool {
    matches!(namespace, Some(namespace) if namespace == expected)
        && matches!(uid, Some(uid) if !uid.is_empty())
        && !name.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_initial_bookmark_rule(annotation, version, result)))]
pub fn cleanup_initial_bookmark(annotation: Option<&str>, version: &str) -> bool {
    matches!(annotation, Some(annotation) if annotation == "true")
        && !version.is_empty()
        && version != "0"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_foreign_orphan_rule(owner_count, controller, pod_name, owner_name, cold, pool, result)))]
pub fn cleanup_foreign_orphan(
    owner_count: usize,
    controller: Option<bool>,
    pod_name: &str,
    owner_name: &str,
    cold: bool,
    pool: bool,
) -> bool {
    owner_count == 1 && matches!(controller, Some(true)) && pod_name == owner_name && (cold || pool)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_parent_matches_rule(namespace, expected_namespace, name, uid, expected_name, expected_uid, result)))]
pub fn cleanup_parent_matches(
    namespace: Option<&str>,
    expected_namespace: &str,
    name: &str,
    uid: Option<&str>,
    expected_name: &str,
    expected_uid: &str,
) -> bool {
    matches!(namespace, Some(namespace) if namespace == expected_namespace)
        && name == expected_name
        && matches!(uid, Some(uid) if uid == expected_uid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_foreign_claim_rule(name, uid, retained_name, retained_uid, result)))]
pub fn cleanup_foreign_claim(
    name: &str,
    uid: &str,
    retained_name: &str,
    retained_uid: &str,
) -> bool {
    name != retained_name && uid != retained_uid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_hex_rule(bytes@, len, result)))]
pub fn cleanup_hex(bytes: &[u8], len: usize) -> bool {
    if bytes.len() != len {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() == len, index <= len,
            forall |i: int| 0 <= i < index ==> cleanup_hex_byte(#[trigger] bytes@[i]),
        decreases len - index,
    ))]
    for index in 0..len {
        let byte = bytes[index];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_pod_claim_match_rule(uid, kind, name, claim_uid, claim_name, result)))]
pub fn cleanup_pod_claim_match(
    uid: &str,
    kind: &str,
    name: &str,
    claim_uid: &str,
    claim_name: &str,
) -> bool {
    uid == claim_uid || kind == "SandboxClaim" && name == claim_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_prefix_rule(text@, prefix@, result)))]
pub fn cleanup_prefix(text: &[u8], prefix: &[u8]) -> bool {
    matches_edge(text, prefix, Edge::Start)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_read_pod_parent_rule(kind, api@, result)))]
pub fn cleanup_read_pod_parent(kind: &str, api: &[u8]) -> bool {
    kind == "Sandbox" && cleanup_prefix(api, b"agents.x-k8s.io/")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_pod_pending_rule(name_hit, tracking_hit, label, claim_uid, owner_hit, result)))]
pub fn cleanup_pod_pending(
    name_hit: bool,
    tracking_hit: bool,
    label: Option<&str>,
    claim_uid: &str,
    owner_hit: bool,
) -> bool {
    name_hit || tracking_hit || matches!(label, Some(uid) if uid == claim_uid) || owner_hit
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_pod_owner_rule(uid, kind, name, claim_uid, claim_name, member_hit, result)))]
pub fn cleanup_pod_owner_matches(
    uid: &str,
    kind: &str,
    name: &str,
    claim_uid: &str,
    claim_name: &str,
    member_hit: bool,
) -> bool {
    cleanup_pod_claim_match(uid, kind, name, claim_uid, claim_name) || member_hit
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_pod_owners_rule(owners@, claim_uid, claim_name, result)))]
pub fn cleanup_has_pod_owner(
    owners: &[(&str, &str, &str, bool)],
    claim_uid: &str,
    claim_name: &str,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners.len(), !cleanup_pod_owners_prefix(owners@, claim_uid, claim_name, index as int),
        decreases owners.len() - index,
    ))]
    while index < owners.len() {
        let (uid, kind, name, member_hit) = owners[index];
        if cleanup_pod_owner_matches(uid, kind, name, claim_uid, claim_name, member_hit) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_parent_read_admitted_rule(named, valid_name, valid_uid, result)))]
pub fn cleanup_parent_read_admitted(named: bool, valid_name: bool, valid_uid: bool) -> bool {
    !named && valid_name && valid_uid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_parent_controller_rule(count, qualified, valid_name, valid_uid, foreign, result)))]
pub fn cleanup_parent_controller(
    count: usize,
    qualified: bool,
    valid_name: bool,
    valid_uid: bool,
    foreign: bool,
) -> bool {
    count == 1 && qualified && valid_name && valid_uid && foreign
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_cold_orphan_rule(name@, valid_uid, result)))]
pub fn cleanup_cold_orphan(name: &[u8], valid_uid: bool) -> bool {
    let prefix = b"cma-claim-";
    cleanup_prefix(name, prefix) && cleanup_hex(&name[prefix.len()..name.len()], 48) && valid_uid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_warm_orphan_rule(config, expected, tracking_label, owner_hash, same_pool, bound, terminating, suffix_valid, result)))]
pub fn cleanup_warm_orphan(
    config: &str,
    expected: &str,
    tracking_label: Option<&str>,
    owner_hash: &str,
    same_pool: bool,
    bound: bool,
    terminating: bool,
    suffix_valid: bool,
) -> bool {
    suffix_valid
        && (!same_pool
            || (bound
                && config == expected
                && terminating
                && matches!(tracking_label, Some(value) if value == owner_hash)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_requires_pod_parent_rule(has_parent, attributed_pool, result)))]
pub fn cleanup_requires_pod_parent(has_parent: bool, attributed_pool: bool) -> bool {
    !has_parent && attributed_pool
}
