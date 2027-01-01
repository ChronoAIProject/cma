//! Verify the authority of a retained configuration and a newly observed cold pool.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("management_plan_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_plan_scope_rule(retained, current, result)))]
pub fn pool_plan_scope_matches(retained: (&str, &str), current: (&str, &str)) -> bool {
    retained.0 == current.0 && retained.1 == current.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_plan_authority_rule(matches_scope, rebuilt_matches, result)))]
pub fn pool_plan_authority_matches(matches_scope: bool, rebuilt_matches: Option<bool>) -> bool {
    matches_scope && matches!(rebuilt_matches, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_cold_authority_rule(spec_matches, policy_matches, expected_template, observed_template, result)))]
pub fn pool_cold_authority_matches(
    spec_matches: bool,
    policy_matches: bool,
    expected_template: Option<&str>,
    observed_template: &str,
) -> bool {
    let same_template = match expected_template {
        Some(expected) => expected == observed_template,
        None => observed_template.is_empty(),
    };
    spec_matches && policy_matches && same_template
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_retained_binding_rule(retained, expected, uids, result)))]
pub fn pool_retained_binding_matches(
    retained: (&str, &str, &str),
    expected: (&str, &str, &str),
    uids: (&str, &str),
) -> bool {
    retained.0 == expected.0
        && retained.1 == expected.1
        && retained.2 == expected.2
        && !uids.0.is_empty()
        && !uids.1.is_empty()
}

// Authorize only the original deterministic Claim name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_claim_name_rule(expected, observed, result)))]
pub fn pool_claim_name_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_definition_byte_bound(bytes, result)))]
pub fn pool_definition_fits(bytes: usize) -> bool {
    bytes <= 128 * 1024
}
