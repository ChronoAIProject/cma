#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("v2_cleanup_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementOwnership {
    Original,
    Foreign,
    UidChanged,
    DefinitionChanged,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_value_matches_rule(value, expected, result)))]
pub fn aborted_value_matches(value: Option<&str>, expected: &str) -> bool {
    matches!(value, Some(value) if value == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_retirement_route_rule(namespace, owner, expected_namespace, expected_owner, uid, expected_uid, kind, expected_kind, digest, expected_digest, result)))]
pub fn retirement_ownership_route(
    namespace: Option<&str>,
    owner: Option<&str>,
    expected_namespace: &str,
    expected_owner: &str,
    uid: Option<&str>,
    expected_uid: Option<&str>,
    kind: Option<&str>,
    expected_kind: &str,
    digest: Option<&str>,
    expected_digest: &str,
) -> RetirementOwnership {
    if !aborted_value_matches(namespace, expected_namespace)
        || !aborted_value_matches(owner, expected_owner)
    {
        RetirementOwnership::Foreign
    } else if matches!(expected_uid, Some(expected) if !aborted_value_matches(uid, expected)) {
        RetirementOwnership::UidChanged
    } else if !aborted_value_matches(kind, expected_kind)
        || !aborted_value_matches(digest, expected_digest)
    {
        RetirementOwnership::DefinitionChanged
    } else {
        RetirementOwnership::Original
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_claim_identity_rule(namespace, owner, key, expected_namespace, expected_owner, expected_key, result)))]
pub fn aborted_claim_identity_matches(
    namespace: Option<&str>,
    owner: Option<&str>,
    key: Option<&str>,
    expected_namespace: &str,
    expected_owner: &str,
    expected_key: &str,
) -> bool {
    aborted_value_matches(namespace, expected_namespace)
        && aborted_value_matches(owner, expected_owner)
        && aborted_value_matches(key, expected_key)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_member_matches_rule(expected_member, member, expected_claim, owner, result)))]
pub fn aborted_member_matches(
    expected_member: Option<&str>,
    member: &str,
    expected_claim: Option<&str>,
    owner: Option<&str>,
) -> bool {
    aborted_value_matches(expected_member, member)
        || matches!(owner, Some(owner) if
            aborted_value_matches(expected_claim, owner) && optional_uid_matches(expected_member, member))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_conflicting_member_rule(recorded_member, qualified, result)))]
pub fn aborted_conflicting_member(recorded_member: Option<&str>, qualified: bool) -> bool {
    recorded_member.is_none() && !qualified
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_optional_uid_matches_rule(expected, actual, result)))]
pub fn optional_uid_matches(expected: Option<&str>, actual: &str) -> bool {
    match expected {
        Some(expected) => expected == actual,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_pod_matches_rule(member, owner, result)))]
pub fn aborted_pod_matches(member: Option<&str>, owner: &str) -> bool {
    aborted_value_matches(member, owner)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_pvc_matches_rule(expected_volume, volume, expected_member, owner, result)))]
pub fn aborted_pvc_matches(
    expected_volume: Option<&str>,
    volume: &str,
    expected_member: Option<&str>,
    owner: Option<&str>,
) -> bool {
    if aborted_value_matches(expected_volume, volume) {
        return true;
    }
    let Some(owner) = owner else {
        return false;
    };
    aborted_value_matches(expected_member, owner) && optional_uid_matches(expected_volume, volume)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_unlinked_descendants_rule(member, volume, pod_owner, volume_owner, result)))]
pub fn aborted_unlinked_descendants(
    member: Option<&str>,
    volume: Option<&str>,
    pod_owner: Option<Option<&str>>,
    volume_owner: Option<Option<&str>>,
) -> bool {
    let unlinked_pod = match pod_owner {
        None => false,
        Some(owner) => member.is_none() || owner.is_none(),
    };
    let unlinked_volume = volume.is_none()
        && match volume_owner {
            None => false,
            Some(None) => true,
            Some(Some(owner)) => !aborted_value_matches(member, owner),
        };
    unlinked_pod || unlinked_volume
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_volume_observation_matches_rule(owner, member, recorded_volume, observed_volume, result)))]
pub fn aborted_volume_observation_matches(
    owner: Option<&str>,
    member: &str,
    recorded_volume: Option<&str>,
    observed_volume: &str,
) -> bool {
    aborted_value_matches(owner, member) || aborted_value_matches(recorded_volume, observed_volume)
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AbortedCheckpointFields<'a> {
    pub claim: Option<&'a str>,
    pub member_name: Option<&'a str>,
    pub member_uid: Option<&'a str>,
    pub volume: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AbortedCleanupAction {
    Checkpoint,
    Wait,
    Delete,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_cleanup_action_rule(previous, next, delete_permitted, result)))]
pub fn aborted_cleanup_action(
    previous: AbortedCheckpointFields<'_>,
    next: AbortedCheckpointFields<'_>,
    delete_permitted: bool,
) -> AbortedCleanupAction {
    use AbortedCleanupAction::{Checkpoint, Delete, Wait};

    if !same_checkpoint_field(previous.claim, next.claim)
        || !same_checkpoint_field(previous.member_name, next.member_name)
        || !same_checkpoint_field(previous.member_uid, next.member_uid)
        || !same_checkpoint_field(previous.volume, next.volume)
    {
        Checkpoint
    } else if delete_permitted {
        Delete
    } else {
        Wait
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_checkpoint_field_rule(previous, next, result)))]
pub fn same_checkpoint_field(previous: Option<&str>, next: Option<&str>) -> bool {
    match (previous, next) {
        (Some(previous), Some(next)) => previous == next,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AbortedDeleteAction {
    Wait,
    Absent,
    Retry,
    ProviderError,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_delete_action_rule(success, status, result)))]
pub fn aborted_delete_action(success: bool, status: Option<u16>) -> AbortedDeleteAction {
    if success {
        AbortedDeleteAction::Wait
    } else {
        match status {
            Some(404) => AbortedDeleteAction::Absent,
            Some(412) => AbortedDeleteAction::Retry,
            _ => AbortedDeleteAction::ProviderError,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_pvc_needs_delete_rule(owner_count, deleting, result)))]
pub fn aborted_pvc_needs_delete(owner_count: usize, deleting: bool) -> bool {
    owner_count == 0 && !deleting
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_owner_ref_matches_rule(api, kind, name, uid, expected_api, expected_kind, expected_name, result)))]
pub fn aborted_owner_ref_matches(
    api: &str,
    kind: &str,
    name: &str,
    uid: &str,
    expected_api: &str,
    expected_kind: &str,
    expected_name: &str,
) -> bool {
    api == expected_api && kind == expected_kind && name == expected_name && !uid.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aborted_first_owner_rule(owners@, api, kind, name, result)))]
pub fn aborted_first_owner_ref(
    owners: &[(&str, &str, &str, &str)],
    api: &str,
    kind: &str,
    name: &str,
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners.len(), aborted_owner_prefix_excluded(owners@, api, kind, name, index as int),
        decreases owners.len() - index,
    ))]
    while index < owners.len() {
        let (observed_api, observed_kind, observed_name, uid) = owners[index];
        if aborted_owner_ref_matches(
            observed_api,
            observed_kind,
            observed_name,
            uid,
            api,
            kind,
            name,
        ) {
            return Some(index);
        }
        index += 1;
    }
    None
}
