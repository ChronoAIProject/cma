//! Evidence for native Pod absence, successor identity and PVC finality.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_inventory_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_pod_presence_rule(observed, captured, owned, result)))]
pub fn cleanup_pod_present(observed: Option<&str>, captured: Option<&str>, owned: bool) -> bool {
    matches!((observed, captured), (Some(observed), Some(captured)) if observed == captured)
        || owned
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_absence_version_rule(observed, result)))]
pub fn cleanup_absence_version(observed: Option<&str>) -> &str {
    match observed {
        Some(version) if !version.is_empty() && version != "0" => version,
        _ => "absent-get",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures member_pod_absence_proved_rule(version, result)))]
pub fn member_pod_absence_proved(version: Option<&str>) -> bool {
    version.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SuccessorPod {
    Original,
    Unowned,
    Successor,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_successor_rule(observed, predecessor, owned, result)))]
pub fn cleanup_successor(observed: Option<&str>, predecessor: &str, owned: bool) -> SuccessorPod {
    if matches!(observed, Some(observed) if observed == predecessor) {
        SuccessorPod::Original
    } else if !owned {
        SuccessorPod::Unowned
    } else {
        SuccessorPod::Successor
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementVolume {
    Replaced,
    Present,
    Absent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_retirement_volume_rule(name, uid, home, generation, native, owned, result)))]
pub fn cleanup_retirement_volume(
    name: Option<&str>,
    uid: Option<&str>,
    home: &str,
    generation: &str,
    native: bool,
    owned: bool,
) -> RetirementVolume {
    let original = matches!(uid, Some(uid) if uid == generation);
    if matches!(name, Some(name) if name == home) && !original {
        RetirementVolume::Replaced
    } else if original && native || owned {
        RetirementVolume::Present
    } else {
        RetirementVolume::Absent
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_owner_rule(api, expected_api, kind, name, expected_name, uid, expected_uid, controller, result)))]
pub fn cleanup_owner_matches(
    api: &str,
    expected_api: &str,
    kind: &str,
    name: &str,
    expected_name: &str,
    uid: &str,
    expected_uid: &str,
    controller: Option<bool>,
) -> bool {
    api == expected_api
        && kind == "SandboxClaim"
        && uid == expected_uid
        && name == expected_name
        && controller == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_member_identity_rule(namespace, expected_namespace, api, kind, uid_valid, version, name_valid, owner_count, owned, result)))]
pub fn cleanup_member_identity(
    namespace: Option<&str>,
    expected_namespace: &str,
    api: Option<&str>,
    kind: Option<&str>,
    uid_valid: bool,
    version: Option<&str>,
    name_valid: bool,
    owner_count: usize,
    owned: bool,
) -> bool {
    cleanup_namespace_matches(namespace, expected_namespace)
        && matches!(api, Some(api) if api == "agents.x-k8s.io/v1beta1")
        && matches!(kind, Some(kind) if kind == "Sandbox")
        && uid_valid
        && matches!(version, Some(version) if !version.is_empty())
        && name_valid
        && owner_count == 1
        && owned
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_namespace_rule(observed, expected, result)))]
pub fn cleanup_namespace_matches(observed: Option<&str>, expected: &str) -> bool {
    matches!(observed, Some(observed) if observed == expected)
}
