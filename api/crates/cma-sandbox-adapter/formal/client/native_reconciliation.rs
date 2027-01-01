use cma_sandbox_adapter::reconciliation_policy::*;
use vstd::prelude::*;

verus! {

pub fn missing_and_changed_provider_values_refuse() {
    proof { reveal_strlit("value"); reveal_strlit("other"); }
    let same = reconcile_value_matches(Some("value"), "value");
    let changed = reconcile_value_matches(Some("other"), "value");
    let missing = reconcile_value_matches(None, "value");
    assert(same && !changed && !missing); // checks reconcile_value_matches_rule with native_reconciliation::missing_and_changed_provider_values_refuse in native_reconciliation::only_the_original_retained_volume_supplies_home_authority
}

pub fn a_saved_cleanup_plan_keeps_both_claim_identifiers() {
    proof { reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit("other"); }
    let exact = reconcile_claim_identity(Some(("name", "uid")), "name", "uid");
    let wrong_name = reconcile_claim_identity(Some(("other", "uid")), "name", "uid");
    let wrong_uid = reconcile_claim_identity(Some(("name", "other")), "name", "uid");
    let missing = reconcile_claim_identity(None, "name", "uid");
    assert(exact && !wrong_name && !wrong_uid && !missing); // checks reconcile_claim_identity_rule with native_reconciliation::a_saved_cleanup_plan_keeps_both_claim_identifiers in native_reconciliation::reconciliation_authority_matches_complete_identity_pairs
}

pub fn patch_readback_keeps_both_the_original_uid_and_exact_annotation() {
    proof { reveal_strlit("uid"); reveal_strlit("plan"); reveal_strlit("other"); }
    let exact = reconcile_published_plan(Some("uid"), Some("uid"), Some("plan"), "plan");
    let rebound = reconcile_published_plan(Some("uid"), Some("other"), Some("plan"), "plan");
    let changed = reconcile_published_plan(Some("uid"), Some("uid"), Some("other"), "plan");
    let missing = reconcile_published_plan(Some("uid"), Some("uid"), None, "plan");
    assert(exact && !rebound && !changed && !missing); // checks reconcile_published_plan_rule with native_reconciliation::patch_readback_keeps_both_the_original_uid_and_exact_annotation in native_reconciliation::only_the_original_claim_can_publish_its_cleanup_plan
}

pub fn retained_home_needs_the_exact_storage_name_and_uid() {
    proof { reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit("other"); }
    let exact = reconcile_retained_identity("name", "uid", "name", "uid");
    let wrong_name = reconcile_retained_identity("other", "uid", "name", "uid");
    let wrong_uid = reconcile_retained_identity("name", "other", "name", "uid");
    assert(exact && !wrong_name && !wrong_uid); // checks reconcile_retained_identity_rule with native_reconciliation::retained_home_needs_the_exact_storage_name_and_uid in native_reconciliation::reconciliation_authority_matches_complete_identity_pairs
}

}
