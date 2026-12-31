use crate::CreateDisposition;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocation_dispatch_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_observed_identity_rule(actual_name, actual_namespace, name, namespace, result)))]
pub fn allocation_observed_identity_matches(
    actual_name: &str,
    actual_namespace: Option<&str>,
    name: &str,
    namespace: &str,
) -> bool {
    actual_name == name && matches!(actual_namespace, Some(actual) if actual == namespace)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_observed_marker_rule(actual, expected, result)))]
pub fn allocation_observed_marker_matches(actual: Option<&str>, expected: &str) -> bool {
    matches!(actual, Some(actual) if actual == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_observed_uid_rule(value, result)))]
pub fn allocation_observed_uid(value: Option<&str>) -> Option<&str> {
    match value {
        Some(uid) if !uid.is_empty() => Some(uid),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_observed_resource_version_rule(value, result)))]
pub fn allocation_observed_resource_version(value: Option<&str>) -> Option<&str> {
    match value {
        Some(version) if !version.is_empty() && version != "0" => Some(version),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_observed_uid_matches_rule(expected, actual, result)))]
pub fn allocation_observed_uid_matches(expected: Option<&str>, actual: &str) -> bool {
    match expected {
        Some(expected) => expected == actual,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_terminal_refused_rule(disposition, result)))]
pub fn allocation_terminal_refused(disposition: CreateDisposition) -> bool {
    matches!(disposition, CreateDisposition::Refused)
}
