//! Exact native retirement receiver and Home evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetirementRoute {
    Uid,
    Typed,
    None,
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementReceiverFields<'a> {
    pub uid: &'a str,
    pub container_id: Option<&'a str>,
    pub restart_count: Option<i32>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_route_rule(receiver, result)))]
pub fn retirement_route(receiver: Option<RetirementReceiverFields<'_>>) -> RetirementRoute {
    match receiver {
        Some(receiver) if receiver.container_id.is_none() && receiver.restart_count.is_none() => {
            RetirementRoute::Uid
        }
        Some(_) => RetirementRoute::Typed,
        None => RetirementRoute::None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_receiver_matches_rule(observed, expected, result)))]
pub fn retirement_receiver_matches(
    observed: RetirementReceiverFields<'_>,
    expected: RetirementReceiverFields<'_>,
) -> bool {
    observed.uid == expected.uid
        && observed.restart_count == expected.restart_count
        && match (observed.container_id, expected.container_id) {
            (Some(observed), Some(expected)) => observed == expected,
            (None, None) => true,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementChecks {
    pub member_uid: bool,
    pub member_spec: bool,
    pub member_version: bool,
    pub absent_pods: bool,
    pub typed_receiver: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_checks_rule(route, member_present, suspended, result)))]
pub fn retirement_checks(
    route: RetirementRoute,
    member_present: bool,
    suspended: bool,
) -> RetirementChecks {
    let uid_only = matches!(route, RetirementRoute::Uid);
    RetirementChecks {
        member_uid: member_present && uid_only,
        member_spec: member_present && !uid_only,
        member_version: member_present && (suspended || uid_only),
        absent_pods: suspended,
        typed_receiver: matches!(route, RetirementRoute::Typed),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_member_absence_rule(present, result)))]
pub fn retirement_member_absent(present: bool) -> bool {
    !present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_legacy_scope_rule(request, scope, result)))]
pub fn retirement_legacy_scope_matches(request: Option<&str>, scope: &str) -> bool {
    match request {
        Some(request) => request == scope,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_probe_rule(deleting, result)))]
pub fn retirement_probe_allowed(deleting: bool) -> bool {
    !deleting
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_version_rule(version, result)))]
pub fn retirement_has_version(version: Option<&str>) -> bool {
    matches!(version, Some(value) if !value.is_empty())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_volume_absence_rule(native, runtime_present, result)))]
pub fn retirement_volume_absence_allowed(native: bool, runtime_present: bool) -> bool {
    native && !runtime_present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_identity_field_rule(observed, expected, result)))]
pub fn retirement_identity_field_matches(observed: Option<&str>, expected: &str) -> bool {
    matches!(observed, Some(value) if value == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_identity_fields_rule(observed, expected, result)))]
pub fn retirement_identity_fields_match(
    observed: (
        &str,
        Option<&str>,
        Option<&str>,
        Option<&str>,
        Option<&str>,
        Option<&str>,
    ),
    expected: (&str, &str, &str, &str, &str),
) -> bool {
    observed.0 == expected.0
        && retirement_identity_field_matches(observed.1, expected.1)
        && retirement_identity_field_matches(observed.2, expected.2)
        && retirement_identity_field_matches(observed.3, expected.3)
        && retirement_identity_field_matches(observed.4, expected.4)
        && retirement_identity_field_matches(observed.5, expected.4)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_socket_rule(bytes@, result)))]
pub fn retirement_socket_result(bytes: &[u8]) -> Option<bool> {
    if bytes.len() != 2 || bytes[1] != b'\n' {
        return None;
    }
    match bytes[0] {
        b'1' => Some(true),
        b'0' => Some(false),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_retirement_probe_rule(probe, expected, result)))]
pub fn hosted_retirement_probe_result(
    probe: Option<(RetirementReceiverFields<'_>, bool)>,
    expected: RetirementReceiverFields<'_>,
) -> Option<bool> {
    match probe {
        Some((observed, unreachable)) if retirement_receiver_matches(observed, expected) => {
            Some(unreachable)
        }
        _ => None,
    }
}
