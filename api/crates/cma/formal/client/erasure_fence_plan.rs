use cma::store::account_erasure::barrier_rules::erasure_fence_plan;
use vstd::prelude::*;

verus! {

fn fence_plan_uses_exact_scalar_catalog_owner_and_literal_cohort() {
    let cohort: &[&str] = &["first", "$owner", "last"];
    let plan = erasure_fence_plan(cohort);
    assert(plan.owner_field@ == "owner"@ && plan.owner_expression@ == "$owner"@ && plan.owner_type@ == "string"@ && plan.collation@ == "simple"@ && plan.cohort@ =~= cohort@ && plan.collections@[0]@ == "agent_profiles"@ && plan.collections@[4]@ == "trigger_definition_revisions"@); // checks erasure_fence_plan_rule with fence_plan_uses_exact_scalar_catalog_owner_and_literal_cohort in store::account_erasure::barrier::fence_filter_requires_a_whole_string_in_the_literal_cohort
}

}
