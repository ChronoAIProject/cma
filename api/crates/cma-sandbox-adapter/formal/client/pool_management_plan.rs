use cma_sandbox_adapter::management_plan_policy::*;
use vstd::prelude::*;

verus! {

pub fn pool_plan_keeps_both_scope_coordinates() {
    proof {
        reveal_strlit("ns"); reveal_strlit("deploy"); reveal_strlit("other");
    }
    let scope = ("ns", "deploy");
    let exact = pool_plan_scope_matches(scope, scope);
    let wrong_namespace = pool_plan_scope_matches(("other", "deploy"), scope);
    let wrong_deployment = pool_plan_scope_matches(("ns", "other"), scope);
    assert(exact && !wrong_namespace && !wrong_deployment); // checks pool_plan_scope_rule with pool_management_plan::pool_plan_keeps_both_scope_coordinates in pool_management_plan::configuration_requires_scope_and_rebuilt_plan
}

pub fn pool_plan_requires_both_scope_and_completed_rebuild() {
    let exact = pool_plan_authority_matches(true, Some(true));
    let wrong_scope = pool_plan_authority_matches(false, Some(true));
    let changed = pool_plan_authority_matches(true, Some(false));
    let skipped = pool_plan_authority_matches(true, None);
    assert(exact && !wrong_scope && !changed && !skipped); // checks pool_plan_authority_rule with pool_management_plan::pool_plan_requires_both_scope_and_completed_rebuild in pool_management_plan::configuration_requires_scope_and_rebuilt_plan
}

pub fn cold_pool_authority_requires_original_template_and_both_matches() {
    proof {
        reveal_strlit("original"); reveal_strlit("other"); reveal_strlit("");
    }
    let exact = pool_cold_authority_matches(true, true, Some("original"), "original");
    let spec = pool_cold_authority_matches(false, true, Some("original"), "original");
    let policy = pool_cold_authority_matches(true, false, Some("original"), "original");
    let replaced = pool_cold_authority_matches(true, true, Some("original"), "other");
    let absent = pool_cold_authority_matches(true, true, None, "original");
    let historical_empty = pool_cold_authority_matches(true, true, None, "");
    assert(exact && !spec && !policy && !replaced && !absent && historical_empty); // checks pool_cold_authority_rule with pool_management_plan::cold_pool_authority_requires_original_template_and_both_matches in pool_management_plan::cold_pool_authority_retains_both_checks_and_template_identity
}

}
