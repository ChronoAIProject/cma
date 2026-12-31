//! Admit only the exact controller recorded by the native pool member.
use crate::NATIVE_POOL_API_VERSION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("metric_controller_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControllerRoute {
    Missing,
    Unsupported,
    WarmPool,
    Claim,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ControllerIdentity<'a> {
    pub member_namespace: Option<&'a str>,
    pub parent_namespace: Option<&'a str>,
    pub uid: Option<&'a str>,
    pub deployment: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    controller_route_rule(owner_count, controller, version, kind, result),
))]
pub fn controller_route(
    owner_count: usize,
    controller: Option<bool>,
    version: &str,
    kind: &str,
) -> ControllerRoute {
    if owner_count != 1 || controller != Some(true) || version != NATIVE_POOL_API_VERSION {
        ControllerRoute::Missing
    } else if kind == "SandboxWarmPool" {
        ControllerRoute::WarmPool
    } else if kind == "SandboxClaim" {
        ControllerRoute::Claim
    } else {
        ControllerRoute::Unsupported
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    controller_identity_rule(observed, expected, unassigned, has_sandbox, has_home, result),
))]
pub fn controller_identity_matches(
    observed: ControllerIdentity<'_>,
    expected: ControllerIdentity<'_>,
    unassigned: bool,
    has_sandbox: bool,
    has_home: bool,
) -> bool {
    observed.member_namespace == expected.member_namespace
        && observed.parent_namespace == expected.parent_namespace
        && observed.uid == expected.uid
        && observed.deployment == expected.deployment
        && (!unassigned || (!has_sandbox && !has_home))
}
