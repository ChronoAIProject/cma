#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("aborted_descendants_spec.rs");

// Rule — Use the retained member UID or a Claim owner that is consistent with both retained UIDs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == aborted_member_owned_rule(
    member_uid, claim_owner_uid, recorded_member_uid, recorded_claim_uid
)))]
pub fn aborted_member_owned(
    member_uid: &str,
    claim_owner_uid: Option<&str>,
    recorded_member_uid: Option<&str>,
    recorded_claim_uid: Option<&str>,
) -> bool {
    if let Some(expected) = recorded_member_uid {
        return expected == member_uid;
    }
    let Some(owner) = claim_owner_uid else {
        return false;
    };
    recorded_claim_uid == None || recorded_claim_uid == Some(owner)
}

// Rule — Require a Sandbox owner. Deployment labels can establish ownership only when no member UID has been established.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == aborted_pod_owned_rule(
    sandbox_owner_uid, active_member_uid, pod_deployment, expected_deployment
)))]
pub fn aborted_pod_owned(
    sandbox_owner_uid: Option<&str>,
    active_member_uid: Option<&str>,
    pod_deployment: Option<&str>,
    expected_deployment: &str,
) -> bool {
    let Some(owner) = sandbox_owner_uid else {
        return false;
    };
    match active_member_uid {
        Some(expected) => owner == expected,
        None => pod_deployment == Some(expected_deployment),
    }
}

// Rule — The original PVC UID suffices. Otherwise require Sandbox ancestry with a matching retained member or a recorded Claim, and no conflicting PVC UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == aborted_storage_owned_rule(
    pvc_uid, sandbox_owner_uid, recorded_pvc_uid, active_member_uid, claim_recorded
)))]
pub fn aborted_storage_owned(
    pvc_uid: &str,
    sandbox_owner_uid: Option<&str>,
    recorded_pvc_uid: Option<&str>,
    active_member_uid: Option<&str>,
    claim_recorded: bool,
) -> bool {
    if let Some(expected) = recorded_pvc_uid {
        return expected == pvc_uid;
    }
    let Some(owner) = sandbox_owner_uid else {
        return false;
    };
    match active_member_uid {
        Some(expected) => owner == expected,
        None => claim_recorded,
    }
}
