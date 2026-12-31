//! Decisions used to verify a native pool object against its submitted spec.

use super::quantity::{omitted_false_defaults, quantity_field};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("model_verify_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedPoolIdentity<'a> {
    pub name: &'a str,
    pub namespace: Option<&'a str>,
    pub group_version: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub uid: Option<&'a str>,
    pub resource_version: Option<&'a str>,
    pub deleting: bool,
    pub owner_count: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DesiredPoolIdentity<'a> {
    pub name: &'a str,
    pub namespace: Option<&'a str>,
    pub group_version: Option<&'a str>,
    pub kind: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_resource_identity_rule(observed, desired, result)))]
pub fn pool_resource_identity(
    observed: ObservedPoolIdentity<'_>,
    desired: DesiredPoolIdentity<'_>,
) -> bool {
    observed.name == desired.name
        && optional_pool_text_matches(observed.namespace, desired.namespace)
        && optional_pool_text_matches(observed.group_version, desired.group_version)
        && optional_pool_text_matches(observed.kind, desired.kind)
        && matches!(observed.uid, Some(uid) if !uid.is_empty())
        && matches!(observed.resource_version, Some(version) if !version.is_empty())
        && !observed.deleting
        && observed.owner_count == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_pool_text_rule(observed, desired, result)))]
pub fn optional_pool_text_matches(observed: Option<&str>, desired: Option<&str>) -> bool {
    match (observed, desired) {
        (None, None) => true,
        (Some(observed), Some(desired)) => observed == desired,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_metadata_value_rule(observed, desired, result)))]
pub fn pool_metadata_value(observed: Option<&str>, desired: &str) -> bool {
    optional_pool_text_matches(observed, Some(desired))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MissingNetworkPolicy {
    Absent,
    Null,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DefaultNetworkManagement<'a> {
    Absent,
    Name(&'a str),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NetworkPolicyComparison {
    ExactPolicyAndManagement,
    ExactManagement,
    AcceptDefaults,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_policy_comparison_rule(desired_policy, observed_policy, desired_management, observed_management, result)))]
pub fn network_policy_comparison<P, M>(
    desired_policy: Option<&P>,
    observed_policy: MissingNetworkPolicy,
    desired_management: Option<&M>,
    observed_management: DefaultNetworkManagement<'_>,
) -> NetworkPolicyComparison {
    if desired_policy.is_some() {
        NetworkPolicyComparison::ExactPolicyAndManagement
    } else if !matches!(
        observed_policy,
        MissingNetworkPolicy::Absent | MissingNetworkPolicy::Null
    ) {
        NetworkPolicyComparison::Refuse
    } else if desired_management.is_some() {
        NetworkPolicyComparison::ExactManagement
    } else if match observed_management {
        DefaultNetworkManagement::Absent => true,
        DefaultNetworkManagement::Name(mode) => mode == "Managed",
        DefaultNetworkManagement::Other => false,
    } {
        NetworkPolicyComparison::AcceptDefaults
    } else {
        NetworkPolicyComparison::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SpecPath {
    pub init: bool,
    pub limits: bool,
    pub readiness: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_spec_path_rule(parent, name, result)))]
pub fn child_spec_path(parent: SpecPath, name: &str) -> SpecPath {
    SpecPath {
        init: parent.init || name == "initContainers",
        limits: (parent.limits || name == "limits") && name != "requests",
        readiness: parent.readiness || name == "readinessProbe",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures omitted_spec_field_rule(parent, name, empty_array, boolean, unsigned, result)))]
pub fn omitted_spec_field(
    parent: SpecPath,
    name: &str,
    empty_array: bool,
    boolean: Option<bool>,
    unsigned: Option<u64>,
) -> bool {
    empty_array
        || (boolean == Some(false) && omitted_false_defaults(name))
        || (parent.readiness && name == "timeoutSeconds" && unsigned == Some(5))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_array_length_rule(observed, desired, result)))]
pub fn pool_array_length(observed: usize, desired: usize) -> bool {
    observed == desired
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_number_comparison_rule(parent, field, observed, desired, result)))]
pub fn pool_number_comparison(
    parent: SpecPath,
    field: Option<&str>,
    observed: Option<u64>,
    desired: Option<u64>,
) -> Option<bool> {
    if optional_pool_text_matches(field, Some("periodSeconds")) && desired == Some(1) {
        Some(matches!(observed, Some(1 | 2)))
    } else if parent.readiness
        && optional_pool_text_matches(field, Some("timeoutSeconds"))
        && desired == Some(5)
    {
        Some(matches!(observed, Some(1 | 5)))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum QuantityComparison {
    ExactValue,
    Canonical {
        legacy_init_limit: Option<&'static str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_spec_quantity_rule(path, field, result)))]
pub fn pool_spec_quantity(path: SpecPath, field: Option<&str>) -> QuantityComparison {
    if !quantity_field(field) {
        return QuantityComparison::ExactValue;
    }
    let init = path.init && path.limits;
    let legacy_init_limit = if init && optional_pool_text_matches(field, Some("cpu")) {
        Some("100m")
    } else if init && optional_pool_text_matches(field, Some("memory")) {
        Some("64Mi")
    } else {
        None
    };
    QuantityComparison::Canonical { legacy_init_limit }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PoolSpecVerdict {
    Matches,
    ConfigurationDrift,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_spec_verdict_rule(kind, matches_spec, result)))]
pub fn pool_spec_verdict(kind: Option<&str>, matches_spec: bool) -> PoolSpecVerdict {
    if matches_spec {
        PoolSpecVerdict::Matches
    } else if optional_pool_text_matches(kind, Some("SandboxTemplate"))
        || optional_pool_text_matches(kind, Some("SandboxWarmPool"))
    {
        PoolSpecVerdict::ConfigurationDrift
    } else {
        PoolSpecVerdict::Conflict
    }
}
