use cma_sandbox_adapter::management_target_policy::*;
use vstd::prelude::*;

verus! {

pub fn pool_admission_checks_both_marker_presences() {
    let open = pool_admission_is_open(false, false);
    let retiring = pool_admission_is_open(true, false);
    let cold = pool_admission_is_open(false, true);
    let both = pool_admission_is_open(true, true);
    assert(open && !retiring && !cold && !both); // checks pool_admission_open_rule with pool_management_target::pool_admission_checks_both_marker_presences in pool_management_target::pool_target_rules_keep_both_markers_and_original_uid
}

pub fn pool_target_allows_zero_after_either_retirement_marker() {
    let open = pool_target_admission_allowed(2, (false, false));
    let retiring = pool_target_admission_allowed(2, (true, false));
    let cold = pool_target_admission_allowed(2, (false, true));
    let ordinary_zero = pool_target_admission_allowed(0, (true, false));
    let cold_zero = pool_target_admission_allowed(0, (false, true));
    assert(open && !retiring && !cold && ordinary_zero && cold_zero); // checks pool_target_admission_rule with pool_management_target::pool_target_allows_zero_after_either_retirement_marker in pool_management_target::pool_target_rules_keep_both_markers_and_original_uid
}

pub fn pool_target_retains_exact_original_uid() {
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let same = pool_target_uid_matches(Some("old"), Some("old"));
    let replaced = pool_target_uid_matches(Some("old"), Some("new"));
    let missing = pool_target_uid_matches(Some("old"), None);
    let unexpectedly_present = pool_target_uid_matches(None, Some("old"));
    let both_missing = pool_target_uid_matches(None, None);
    assert(same && !replaced && !missing && !unexpectedly_present && both_missing); // checks pool_target_uid_rule with pool_management_target::pool_target_retains_exact_original_uid in pool_management_target::pool_target_rules_keep_both_markers_and_original_uid
}

pub fn pool_target_recovery_requires_same_uid_and_verified_spec() {
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let exact = pool_target_recovery_matches(Some("old"), Some("old"), Some(true));
    let replaced = pool_target_recovery_matches(Some("old"), Some("new"), Some(true));
    let drift = pool_target_recovery_matches(Some("old"), Some("old"), Some(false));
    let not_verified = pool_target_recovery_matches(Some("old"), Some("old"), None);
    assert(exact && !replaced && !drift && !not_verified); // checks pool_target_recovery_rule with pool_management_target::pool_target_recovery_requires_same_uid_and_verified_spec in pool_management_target::pool_target_rules_keep_both_markers_and_original_uid
}

pub fn pool_target_only_patches_a_changed_qualified_replica_count() {
    let equal = pool_target_needs_patch(1000, 1000);
    let up = pool_target_needs_patch(2, 3);
    let down = pool_target_needs_patch(2, 0);
    assert(!equal && up && down); // checks pool_target_needs_patch_rule with pool_management_target::pool_target_only_patches_a_changed_qualified_replica_count in pool_management_target::pool_target_patch_decision_preserves_qualified_json_equality
}

pub fn resize_checks_seed_only_for_positive_target_and_relevant_resources() {
    let healthy = pool_resize_checks_seed(1, true, false);
    let drift = pool_resize_checks_seed(1, false, true);
    let other = pool_resize_checks_seed(1, false, false);
    let zero = pool_resize_checks_seed(0, true, false);
    let zero_drift = pool_resize_checks_seed(0, false, true);
    assert(healthy && drift && !other && !zero && !zero_drift); // checks pool_resize_check_seed_rule with pool_management_target::resize_checks_seed_only_for_positive_target_and_relevant_resources in pool_management_target::resize_seed_check_requires_positive_target_and_relevant_resources
}
pub fn seed_requires_exact_uid_format_and_true_ready() {
    proof { reveal_strlit("uid"); reveal_strlit("other"); reveal_strlit("1"); reveal_strlit("2"); }
    let exact = pool_seed_matches("uid", Some("uid"), false, Some("1"), Some(true));
    let replaced = pool_seed_matches("uid", Some("other"), false, Some("1"), Some(true));
    let no_uid = pool_seed_matches("uid", None, false, Some("1"), Some(true));
    let deleting = pool_seed_matches("uid", Some("uid"), true, Some("1"), Some(true));
    let changed_format = pool_seed_matches("uid", Some("uid"), false, Some("2"), Some(true));
    let no_format = pool_seed_matches("uid", Some("uid"), false, None, Some(true));
    let unready = pool_seed_matches("uid", Some("uid"), false, Some("1"), Some(false));
    let bad_ready = pool_seed_matches("uid", Some("uid"), false, Some("1"), None);
    assert(exact && !replaced && !no_uid && !deleting && !changed_format && !no_format && !unready && !bad_ready); // checks pool_seed_identity_rule with pool_management_target::seed_requires_exact_uid_format_and_true_ready in pool_management_target::seed_rule_requires_original_live_ready_snapshot
}

pub fn pool_failed_create_keeps_the_exact_readback_payload() {
    let recovered = pool_create_readback(504u32, Ok(Some(7u32)));
    let absent = pool_create_readback::<u32, u32>(504, Ok(None));
    let failed = pool_create_readback::<u32, u32>(504, Err(429));
    assert(recovered == Ok(7) && absent == Err(504) && failed == Err(429)); // checks pool_create_readback_rule with pool_management_target::pool_failed_create_keeps_the_exact_readback_payload in pool_management_target::pool_create_recovers_once_and_preserves_provider_error_order
}

pub fn original_spec_error_yields_only_to_an_actual_retirement_marker() {
    let matching = bound_pool_spec_result::<u32>(Ok(()), true, true);
    let mismatch = bound_pool_spec_result(Err(5u32), false, false);
    let ordinary = bound_pool_spec_result(Err(5u32), true, false);
    let cold = bound_pool_spec_result(Err(5u32), false, true);
    assert(matching == Ok(()) && mismatch == Err(BoundPoolSpecError::Verification(5)) && ordinary == Err(BoundPoolSpecError::Retiring) && cold == Err(BoundPoolSpecError::Retiring)); // checks bound_pool_spec_result_rule with pool_management_target::original_spec_error_yields_only_to_an_actual_retirement_marker in pool_management_target::bound_pool_spec_verification_keeps_template_and_retirement_error_priority
}

}
