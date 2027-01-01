//! Authority and complete absence for the original native Claim rollback.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_rollback_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_rollback_matches_rule(observed, expected, result)))]
pub fn claim_rollback_member_matches(observed: &str, expected: &str) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_rollback_members_rule(members@, name, uid, result)))]
pub fn claim_rollback_has_member(members: &[(&str, &str)], name: &str, uid: Option<&str>) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= members.len(), !claim_rollback_members_prefix(members@, name, uid, index as int),
        decreases members.len() - index,
    ))]
    while index < members.len() {
        let (member_name, member_uid) = members[index];
        if claim_rollback_member_matches(member_name, name)
            && match uid {
                Some(expected) => claim_rollback_member_matches(member_uid, expected),
                None => true,
            }
        {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_rollback_owner_rule(kind, name, claim, result)))]
pub fn claim_rollback_member_owner(kind: &str, name: &str, claim: &str) -> bool {
    kind == "SandboxClaim" && name == claim
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_rollback_owners_rule(owners@, claim, result)))]
pub fn claim_rollback_has_claim_owner(owners: &[(&str, &str)], claim: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners.len(), !claim_rollback_owners_prefix(owners@, claim, index as int),
        decreases owners.len() - index,
    ))]
    while index < owners.len() {
        let (kind, name) = owners[index];
        if claim_rollback_member_owner(kind, name, claim) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_rollback_blocks_rule(namespace, expected, name, claim, recorded_member, owned, result)))]
pub fn claim_rollback_member_blocks(
    namespace: Option<&str>,
    expected: &str,
    name: &str,
    claim: &str,
    recorded_member: bool,
    owned: bool,
) -> bool {
    !matches!(namespace, Some(value) if value == expected)
        || name == claim
        || recorded_member
        || owned
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_rollback_refusal_rule(object, recorded, runtime, result)))]
pub fn claim_rollback_refusal_matches(object: bool, recorded: bool, runtime: bool) -> bool {
    !object && !recorded && !runtime
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_rollback_subject_rule(observed, original, result)))]
pub fn claim_rollback_subject_matches(observed: (&str, u64), original: (&str, u64)) -> bool {
    observed.0 == original.0 && observed.1 == original.1
}
