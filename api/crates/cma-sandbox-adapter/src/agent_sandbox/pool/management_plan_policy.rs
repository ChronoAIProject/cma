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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RecordedPoolImageAdmission {
    CheckCurrent,
    AcceptHistorical,
    RefuseHistorical,
}

// Contract 3 may replay only with the original bootstrap label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_pool_image_admission_rule(contract, bootstrap, result)))]
pub fn recorded_pool_image_admission(
    contract: Option<&str>,
    bootstrap: Option<&str>,
) -> RecordedPoolImageAdmission {
    if !matches!(contract, Some(contract) if contract == "3") {
        RecordedPoolImageAdmission::CheckCurrent
    } else if matches!(bootstrap, Some(bootstrap) if bootstrap == "1") {
        RecordedPoolImageAdmission::AcceptHistorical
    } else {
        RecordedPoolImageAdmission::RefuseHistorical
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_definition_byte_bound(bytes, result)))]
pub fn pool_definition_fits(bytes: usize) -> bool {
    bytes <= 128 * 1024
}
