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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures current_pool_assignment_label_rule(observed, required, result)))]
pub fn current_pool_assignment_label_matches(observed: Option<&str>, required: &str) -> bool {
    matches!(observed, Some(label) if label == required)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_spec_layout_rule(full_home, observed, required, result)))]
pub fn pool_spec_layout_allowed(full_home: bool, observed: Option<&str>, required: &str) -> bool {
    !full_home || matches!(observed, Some(observed) if observed == required)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_spec_bytes_rule(bytes, result)))]
pub fn pool_spec_bytes_fit(bytes: usize) -> bool {
    bytes <= 64 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PoolSpecFields<'a> {
    pub uri: &'a str,
    pub repository: &'a str,
    pub digest_valid: bool,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub storage_class_valid: bool,
    pub native_home: bool,
    pub seed_name_valid: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_image_uri_whitespace_rule(uri@, result)))]
pub fn pool_image_uri_has_whitespace(uri: &str) -> bool {
    let mut scalars = uri.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant pool_uri_prefix_has_no_whitespace(
            uri@,
            vstd::std_specs::iter::IteratorSpec::remaining(&scalars),
        ),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return false;
        };
        if scalar.is_whitespace() {
            return true;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_spec_fields_rule(fields, result)))]
pub fn pool_spec_fields_allowed(fields: PoolSpecFields<'_>) -> bool {
    if fields.repository.as_bytes().is_empty() || !fields.digest_valid || fields.uri.as_bytes().len() > 2048 {
        return false;
    }
    let has_whitespace = pool_image_uri_has_whitespace(fields.uri);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(pool_image_uri_whitespace_rule(fields.uri@, true) == has_whitespace);
    }
    !has_whitespace
        && 1 <= fields.cpu_millis && fields.cpu_millis <= 1_048_576
        && 1 <= fields.memory_mib && fields.memory_mib <= 1_048_576
        && fields.storage_class_valid
        && (fields.native_home || fields.seed_name_valid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_definition_byte_bound(bytes, result)))]
pub fn pool_definition_fits(bytes: usize) -> bool {
    bytes <= 128 * 1024
}
