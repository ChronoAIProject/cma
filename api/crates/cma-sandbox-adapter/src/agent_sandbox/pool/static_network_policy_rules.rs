#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("static_network_policy_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures static_network_policy_identity_rule(actual_name, name, actual_namespace, namespace, deleting, uid, version, owned, result)))]
pub fn static_network_policy_identity_matches(
    actual_name: &str,
    name: &str,
    actual_namespace: Option<&str>,
    namespace: Option<&str>,
    deleting: bool,
    uid: Option<&str>,
    version: Option<&str>,
    owned: bool,
) -> bool {
    let same_namespace = match (actual_namespace, namespace) {
        (Some(actual), Some(expected)) => actual == expected,
        (None, None) => true,
        _ => false,
    };
    actual_name == name
        && same_namespace
        && !deleting
        && !owned
        && matches!(uid, Some(uid) if !uid.is_empty())
        && matches!(version, Some(version) if !version.is_empty())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures static_network_policy_value_rule(actual, expected, result)))]
pub fn static_network_policy_value_matches(actual: Option<&str>, expected: &str) -> bool {
    matches!(actual, Some(actual) if actual == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures static_network_policy_rules_match_rule(selector, types, ingress, egress, result)))]
pub fn static_network_policy_rules_match(
    selector: bool,
    types: bool,
    ingress: bool,
    egress: bool,
) -> bool {
    selector && types && ingress && egress
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures static_network_policy_cached_identity_rule(actual_namespace, namespace, owner, deployment, controlled, result)))]
pub fn static_network_policy_cached_identity(
    actual_namespace: Option<&str>,
    namespace: &str,
    owner: Option<&str>,
    deployment: &str,
    controlled: bool,
) -> bool {
    matches!(actual_namespace, Some(actual) if actual == namespace)
        && matches!(owner, Some(owner) if owner == deployment)
        && !controlled
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures static_network_policy_cache_matches_rule(deleting, ingress_equal, egress_equal, result)))]
pub fn static_network_policy_cache_matches(
    deleting: bool,
    ingress_equal: bool,
    egress_equal: bool,
) -> bool {
    !deleting && ingress_equal && egress_equal
}
