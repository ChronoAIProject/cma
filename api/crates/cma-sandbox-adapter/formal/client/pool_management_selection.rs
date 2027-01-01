use cma_sandbox_adapter::management_selection::*;
use vstd::prelude::*;

verus! {

pub fn selection_canary_requires_both_native_and_full_home() {
    let ordinary = pool_selection_canary_allowed(false, false, false);
    let admitted = pool_selection_canary_allowed(true, true, true);
    let native_only = pool_selection_canary_allowed(true, true, false);
    let full_only = pool_selection_canary_allowed(true, false, true);
    assert(ordinary && admitted && !native_only && !full_only); // checks pool_selection_canary_rule with pool_management_selection::selection_canary_requires_both_native_and_full_home in pool_management_selection::selection_checks_canary_mode_and_observed_request_identity
}

pub fn selection_requires_original_sandbox_and_no_attached_volumes() {
    proof { reveal_strlit("sandbox-a"); reveal_strlit("sandbox-b"); }
    let original = pool_selection_request_matches("sandbox-a", "sandbox-a", 0);
    let changed_sandbox = pool_selection_request_matches("sandbox-b", "sandbox-a", 0);
    let volume = pool_selection_request_matches("sandbox-a", "sandbox-a", 1);
    assert(original && !changed_sandbox && !volume); // checks pool_selection_request_rule with pool_management_selection::selection_requires_original_sandbox_and_no_attached_volumes in pool_management_selection::selection_checks_canary_mode_and_observed_request_identity
}

pub fn selection_requires_both_matches_and_positive_current_counts() {
    let available = pool_selection_matches((true, true), (true, 1, 1));
    let wrong_spec = pool_selection_matches((false, true), (true, 1, 1));
    let wrong_policy = pool_selection_matches((true, false), (true, 1, 1));
    let stale = pool_selection_matches((true, true), (false, 1, 1));
    let disabled = pool_selection_matches((true, true), (true, 0, 1));
    let no_spare = pool_selection_matches((true, true), (true, 1, 0));
    assert(available && !wrong_spec && !wrong_policy && !stale && !disabled && !no_spare); // checks pool_selection_ready_rule with pool_management_selection::selection_requires_both_matches_and_positive_current_counts in pool_management_selection::selection_uses_both_policy_matches_and_actual_ready_counts
}

pub fn legacy_selection_checks_exact_image_each_resource_and_both_policies() {
    proof {
        reveal_strlit("admitted"); reveal_strlit("old"); reveal_strlit("750m"); reveal_strlit("0750m");
        reveal_strlit("1536Mi"); reveal_strlit("01536Mi");
    }
    let images = (false, "admitted", "admitted");
    let limits = (Some("750m"), "750m", Some("1536Mi"), "1536Mi");
    let policies = (true, true);
    let ready = (true, 1, 1);
    let eligible = pool_selection_legacy_matches(images, limits, policies, ready);
    let canary = pool_selection_legacy_matches((true, "admitted", "admitted"), limits, policies, ready);
    let wrong_image = pool_selection_legacy_matches((false, "old", "admitted"), limits, policies, ready);
    let wrong_cpu = pool_selection_legacy_matches(images, (Some("0750m"), "750m", Some("1536Mi"), "1536Mi"), policies, ready);
    let wrong_memory = pool_selection_legacy_matches(images, (Some("750m"), "750m", Some("01536Mi"), "1536Mi"), policies, ready);
    let missing_cpu = pool_selection_legacy_matches(images, (None, "750m", Some("1536Mi"), "1536Mi"), policies, ready);
    let missing_memory = pool_selection_legacy_matches(images, (Some("750m"), "750m", None, "1536Mi"), policies, ready);
    let home = pool_selection_legacy_matches(images, limits, (false, true), ready);
    let pod_policy = pool_selection_legacy_matches(images, limits, (true, false), ready);
    let stale = pool_selection_legacy_matches(images, limits, policies, (false, 1, 1));
    assert(eligible && !canary && !wrong_image && !wrong_cpu && !wrong_memory && !missing_cpu && !missing_memory && !home && !pod_policy && !stale); // checks pool_selection_legacy_rule with pool_management_selection::legacy_selection_checks_exact_image_each_resource_and_both_policies in pool_management_selection::legacy_selection_requires_original_text_and_non_canary_pool
}

pub fn selection_requires_the_admitted_image_uri() {
    proof { reveal_strlit("admitted"); reveal_strlit("other"); }
    let exact = pool_selection_image_matches("admitted", "admitted");
    let changed = pool_selection_image_matches("other", "admitted");
    assert(exact && !changed); // checks pool_selection_image_rule with pool_management_selection::selection_requires_the_admitted_image_uri in pool_management_selection::cold_selection_keeps_image_and_reflector_admission
}

pub fn missing_cold_pool_requires_v2_for_ordinary_request_with_reflector() {
    let standalone = pool_missing_cold_can_create(false, false);
    let standalone_canary = pool_missing_cold_can_create(false, true);
    let canary_with_reflector = pool_missing_cold_can_create(true, true);
    let ordinary_with_reflector = pool_missing_cold_can_create(true, false);
    assert(standalone && standalone_canary && canary_with_reflector && !ordinary_with_reflector); // checks pool_missing_cold_rule with pool_management_selection::missing_cold_pool_requires_v2_for_ordinary_request_with_reflector in pool_management_selection::cold_selection_keeps_image_and_reflector_admission
}

}
