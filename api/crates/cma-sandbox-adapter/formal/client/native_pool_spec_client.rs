use cma_sandbox_adapter::pool_model_verify_policy::*;
use vstd::prelude::*;

verus! {

pub fn pool_identity_binds_the_version_and_uid() {
    proof {
        reveal_strlit("uid");
        reveal_strlit("7");
        reveal_strlit("");
    }
    let observed = ObservedPoolIdentity {
        name: "pool", namespace: Some("fixture"), group_version: Some("v1"), kind: Some("SandboxWarmPool"),
        uid: Some("uid"), resource_version: Some("7"), deleting: false, owner_count: 0,
    };
    let wanted = DesiredPoolIdentity {
        name: "pool", namespace: Some("fixture"), group_version: Some("v1"), kind: Some("SandboxWarmPool"),
    };
    let current = pool_resource_identity(observed, wanted);
    let absent = pool_resource_identity(
        ObservedPoolIdentity { resource_version: None, ..observed },
        wanted,
    );
    let empty_uid = pool_resource_identity(
        ObservedPoolIdentity { uid: Some(""), ..observed },
        wanted,
    );
    assert(current && !absent && !empty_uid); // checks pool_resource_identity_rule with native_pool_spec::pool_identity_binds_the_version_and_uid in native_pool_spec::pool_verification_requires_exact_owned_identity
}

pub fn optional_pool_identity_requires_exact_value() {
    let absent = optional_pool_text_matches(None, None);
    let exact = optional_pool_text_matches(Some("v1"), Some("v1"));
    let missing = optional_pool_text_matches(None, Some("v1"));
    let different = optional_pool_text_matches(Some("v2"), Some("v1"));
    assert(absent && exact && !missing && !different); // checks optional_pool_text_rule with native_pool_spec::optional_pool_identity_requires_exact_value in native_pool_spec::pool_verification_requires_exact_owned_identity
}

pub fn pool_identity_metadata_requires_the_observed_value() {
    let matches = pool_metadata_value(Some("owner"), "owner");
    let different = pool_metadata_value(Some("another"), "owner");
    let missing = pool_metadata_value(None, "owner");
    assert(matches && !different && !missing); // checks pool_metadata_value_rule with native_pool_spec::pool_identity_metadata_requires_the_observed_value in native_pool_spec::pool_verification_requires_exact_owned_identity
}

pub fn network_default_requires_absent_or_null_policy() {
    let exact = network_policy_comparison(Some(&1u8), MissingNetworkPolicy::Other, Some(&2u8), DefaultNetworkManagement::Other);
    let old_default = network_policy_comparison(None::<&u8>, MissingNetworkPolicy::Null, None::<&u8>, DefaultNetworkManagement::Name("Managed"));
    let held = network_policy_comparison(None::<&u8>, MissingNetworkPolicy::Other, None::<&u8>, DefaultNetworkManagement::Absent);
    let mismatched = network_policy_comparison(None::<&u8>, MissingNetworkPolicy::Absent, None::<&u8>, DefaultNetworkManagement::Other);
    assert((exact is ExactPolicyAndManagement) && (old_default is AcceptDefaults) && (held is Refuse) && (mismatched is Refuse)); // checks network_policy_comparison_rule with native_pool_spec::network_default_requires_absent_or_null_policy in native_pool_spec::pool_verification_keeps_network_defaults_and_exact_management
}

pub fn nested_requests_clear_the_init_limit_path() {
    let initial = SpecPath { init: false, limits: false, readiness: false };
    let init = child_spec_path(initial, "initContainers");
    let limits = child_spec_path(init, "limits");
    let requests = child_spec_path(limits, "requests");
    assert(limits.init && limits.limits && requests.init && !requests.limits && !requests.readiness); // checks child_spec_path_rule with native_pool_spec::nested_requests_clear_the_init_limit_path in native_pool_spec::pool_spec_projection_keeps_cardinality_and_context
}

pub fn only_named_absences_are_accepted() {
    let probe = SpecPath { init: false, limits: false, readiness: true };
    let absence = omitted_spec_field(probe, "timeoutSeconds", false, None, Some(5));
    let ordinary = omitted_spec_field(
        SpecPath { readiness: false, ..probe }, "timeoutSeconds", false, None, Some(5));
    let foreign_false = omitted_spec_field(probe, "unknown", false, Some(false), None);
    assert(absence && !ordinary && !foreign_false); // checks omitted_spec_field_rule with native_pool_spec::only_named_absences_are_accepted in native_pool_spec::pool_spec_projection_keeps_cardinality_and_context
}

pub fn all_array_positions_must_be_present() {
    let exact = pool_array_length(2, 2);
    let surplus = pool_array_length(3, 2);
    let missing = pool_array_length(1, 2);
    assert(exact && !surplus && !missing); // checks pool_array_length_rule with native_pool_spec::all_array_positions_must_be_present in native_pool_spec::pool_spec_projection_keeps_cardinality_and_context
}

pub fn only_the_observed_legacy_probe_values_match() {
    let probe = SpecPath { init: false, limits: false, readiness: true };
    let period = pool_number_comparison(probe, Some("periodSeconds"), Some(2), Some(1));
    let timeout = pool_number_comparison(probe, Some("timeoutSeconds"), Some(1), Some(5));
    let wrong = pool_number_comparison(probe, Some("timeoutSeconds"), Some(2), Some(5));
    assert(period == Some(true) && timeout == Some(true) && wrong == Some(false)); // checks pool_number_comparison_rule with native_pool_spec::only_the_observed_legacy_probe_values_match in native_pool_spec::pool_spec_projection_keeps_cardinality_and_context
}

pub fn legacy_quantity_keeps_only_the_exact_init_limit() {
    let init = SpecPath { init: true, limits: true, readiness: false };
    let permitted = pool_spec_quantity(init, Some("cpu"));
    let requests = pool_spec_quantity(SpecPath { limits: false, ..init }, Some("cpu"));
    let raw = pool_spec_quantity(init, Some("env"));
    let permitted_limit = match permitted {
        QuantityComparison::Canonical { legacy_init_limit } => legacy_init_limit,
        QuantityComparison::ExactValue => None,
    };
    let requests_have_no_fallback = match requests {
        QuantityComparison::Canonical { legacy_init_limit } => legacy_init_limit.is_none(),
        QuantityComparison::ExactValue => false,
    };
    let ghost exact_limit = permitted_limit.is_some() && permitted_limit.unwrap()@ == "100m"@;
    assert(exact_limit && requests_have_no_fallback && (raw is ExactValue)); // checks pool_spec_quantity_rule with native_pool_spec::legacy_quantity_keeps_only_the_exact_init_limit in native_pool_spec::pool_spec_projection_keeps_cardinality_and_context
}

pub fn drift_distinguishes_the_retained_kind() {
    let valid = pool_spec_verdict(Some("SandboxClaim"), true);
    let template = pool_spec_verdict(Some("SandboxTemplate"), false);
    let warm = pool_spec_verdict(Some("SandboxWarmPool"), false);
    let claim = pool_spec_verdict(Some("SandboxClaim"), false);
    assert((valid is Matches) && (template is ConfigurationDrift) && (warm is ConfigurationDrift) && (claim is Conflict)); // checks pool_spec_verdict_rule with native_pool_spec::drift_distinguishes_the_retained_kind in native_pool_spec::pool_verification_keeps_network_defaults_and_exact_management
}

}
