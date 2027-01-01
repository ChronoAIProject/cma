//! Select routing values before the original profile and custody effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_route_rules_spec.rs");

/// Rule — Use the exact installed member. A fixture fallback cannot replace a present member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_route_member_rule(installed, fallback, result)))]
pub fn lifecycle_route_member<'a>(
    installed: Option<&'a str>,
    fallback: Option<&'a str>,
) -> Option<&'a str> {
    match installed {
        Some(member) => Some(member),
        None => fallback,
    }
}

/// Rule — Only actual installed routing can lead to an admission token for a child.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_child_admission_rule(installed_member, lease_token, result)))]
pub fn lifecycle_child_admission<'a>(
    installed_member: Option<&str>,
    lease_token: &'a str,
) -> Option<&'a str> {
    match installed_member {
        Some(_) => Some(lease_token),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleRoutingEffect<T> {
    Unscoped,
    Scoped(T),
}

/// Rule — The routed effect receives the same installed scope. Without it only the unscoped effect is available.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_routing_effect_rule(installed, result)))]
pub fn lifecycle_routing_effect<T>(installed: Option<T>) -> LifecycleRoutingEffect<T> {
    match installed {
        Some(routing) => LifecycleRoutingEffect::Scoped(routing),
        None => LifecycleRoutingEffect::Unscoped,
    }
}
