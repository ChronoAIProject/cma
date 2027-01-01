//! Admission for native and legacy pool selection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("management_selection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_selection_canary_rule(canary, native_home, full_home, result)))]
pub fn pool_selection_canary_allowed(canary: bool, native_home: bool, full_home: bool) -> bool {
    !canary || native_home && full_home
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_selection_request_rule(sandbox, home_sandbox, volume_count, result)))]
pub fn pool_selection_request_matches(
    sandbox: &str,
    home_sandbox: &str,
    volume_count: usize,
) -> bool {
    sandbox == home_sandbox && volume_count == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_selection_ready_rule(identity, readiness, result)))]
pub fn pool_selection_matches(identity: (bool, bool), readiness: (bool, u32, u32)) -> bool {
    let (spec_matches, policy_matches) = identity;
    let (observed, desired, ready) = readiness;
    spec_matches && policy_matches && observed && desired > 0 && ready > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_selection_legacy_rule(candidate, resources, policies, readiness, result)))]
pub fn pool_selection_legacy_matches(
    candidate: (bool, &str, &str),
    resources: (Option<&str>, &str, Option<&str>, &str),
    policies: (bool, bool),
    readiness: (bool, u32, u32),
) -> bool {
    let (canary, pool_image, request_image) = candidate;
    let (cpu, expected_cpu, memory, expected_memory) = resources;
    let (home_matches, policy_matches) = policies;
    !canary
        && pool_image == request_image
        && matches!(cpu, Some(value) if value == expected_cpu)
        && matches!(memory, Some(value) if value == expected_memory)
        && pool_selection_matches((home_matches, policy_matches), readiness)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_selection_image_rule(requested, admitted, result)))]
pub fn pool_selection_image_matches(requested: &str, admitted: &str) -> bool {
    requested == admitted
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_missing_cold_rule(reflector_present, canary, result)))]
pub fn pool_missing_cold_can_create(reflector_present: bool, canary: bool) -> bool {
    !reflector_present || canary
}
