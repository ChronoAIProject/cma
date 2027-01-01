//! Native suspension and resume permit, resource-version and successor decisions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("suspension_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspend_permit_identity_matches_rule(runtime, admitted_runtime, uid, admitted_uid, generation, version, operation_id_valid, result)))]
pub fn permit_identity_matches(
    runtime: &str,
    admitted_runtime: &str,
    uid: &str,
    admitted_uid: &str,
    generation: u64,
    version: &str,
    operation_id_valid: bool,
) -> bool {
    runtime == admitted_runtime
        && uid == admitted_uid
        && generation > 0
        && !version.is_empty()
        && operation_id_valid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TransitionVersion<'a> {
    Current(&'a str),
    Missing,
    Changed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspend_transition_version_route_rule(actual, admitted, result)))]
pub fn transition_version_route<'a>(
    actual: Option<&'a str>,
    admitted: Option<&str>,
) -> TransitionVersion<'a> {
    let Some(version) = actual else {
        return TransitionVersion::Missing;
    };
    if version.is_empty() {
        return TransitionVersion::Missing;
    }
    match admitted {
        Some(expected) if expected != version => TransitionVersion::Changed,
        _ => TransitionVersion::Current(version),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspend_successor_matches_rule(previous, next, volumes, requests_equal, result)))]
pub fn successor_matches(previous: u64, next: u64, volumes: usize, requests_equal: bool) -> bool {
    next > previous && volumes > 0 && requests_equal
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const SUSPENDED_RECHECK_NS: u128 = 5_000_000_000;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures must_recheck_suspension_rule(verified, elapsed_ns, result)))]
pub fn must_recheck_suspension(verified: bool, elapsed_ns: u128) -> bool {
    !verified || elapsed_ns >= SUSPENDED_RECHECK_NS
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspension_owner_matches_rule(observed_uid, uid, result)))]
pub fn suspension_owner_matches(observed_uid: &str, uid: &str) -> bool {
    observed_uid == uid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SuspensionPollAction {
    Wait,
    ConfirmMember,
    Complete,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspension_poll_action_rule(still_owned, fresh, rechecked, pod_present, result)))]
pub fn suspension_poll_action(
    still_owned: bool,
    fresh: bool,
    rechecked: bool,
    pod_present: bool,
) -> SuspensionPollAction {
    if still_owned {
        SuspensionPollAction::Wait
    } else if fresh && (rechecked || !pod_present) {
        SuspensionPollAction::Complete
    } else {
        SuspensionPollAction::ConfirmMember
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_suspend_conflict_rule(status, result)))]
pub fn prepared_suspend_conflict(status: Option<u16>) -> bool {
    status == Some(409)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspension_patch_uid_matches_rule(observed, original, result)))]
pub fn suspension_patch_uid_matches(observed: Option<&str>, original: Option<&str>) -> bool {
    match (observed, original) {
        (Some(observed), Some(original)) => observed == original,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SuspendObservedMode {
    Running,
    Suspended,
    Unsupported,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspend_observed_mode_rule(mode, result)))]
pub fn suspend_observed_mode(mode: Option<&str>) -> SuspendObservedMode {
    match mode {
        Some(mode) if mode == "Running" => SuspendObservedMode::Running,
        Some(mode) if mode == "Suspended" => SuspendObservedMode::Suspended,
        _ => SuspendObservedMode::Unsupported,
    }
}
