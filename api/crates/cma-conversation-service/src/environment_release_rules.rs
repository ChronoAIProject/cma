//! Exact lineage that may release a mounted environment observation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("environment_release_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EnvironmentRuntime<'a> {
    pub boot: Option<&'a str>,
    pub runtime: &'a str,
    pub version: &'a str,
    pub generation: Option<u64>,
    pub bound_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EnvironmentReleaseValues<'a, Home, Credential> {
    pub runtime: Option<EnvironmentRuntime<'a>>,
    pub home: &'a Home,
    pub status: u8,
    pub credential: &'a Credential,
    pub agent: Option<(&'a str, &'a str)>,
}

// Rule — Compare the complete optional runtime binding including its original binding time.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures environment_runtime_matches_rule(left, right, equal)))]
pub fn environment_runtime_matches(
    left: Option<EnvironmentRuntime<'_>>,
    right: Option<EnvironmentRuntime<'_>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            let boot = match (left.boot, right.boot) {
                (None, None) => true,
                (Some(left), Some(right)) => left == right,
                _ => false,
            };
            boot
                && left.runtime == right.runtime
                && left.version == right.version
                && left.generation == right.generation
                && left.bound_at == right.bound_at
        }
        _ => false,
    }
}

// Rule — Release only if every captured lineage component still matches, preserving the original comparison order.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    requires environment_release_comparisons(&left, &right, home_eq, credential_eq),
    ensures environment_release_matches_rule(&left, &right, equal),
))]
pub fn environment_release_matches<'a, Home, Credential>(
    left: EnvironmentReleaseValues<'a, Home, Credential>,
    right: EnvironmentReleaseValues<'a, Home, Credential>,
    home_eq: impl FnOnce(&'a Home, &'a Home) -> bool,
    credential_eq: impl FnOnce(&'a Credential, &'a Credential) -> bool,
) -> bool {
    if !environment_runtime_matches(left.runtime, right.runtime)
        || !home_eq(left.home, right.home)
        || left.status != right.status
        || !credential_eq(left.credential, right.credential)
    {
        return false;
    }
    match (left.agent, right.agent) {
        (None, None) => true,
        (Some((left_id, left_created)), Some((right_id, right_created))) => {
            left_id == right_id && left_created == right_created
        }
        _ => false,
    }
}
