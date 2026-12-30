use cma_conversation_service::{confirmed_fold_is_fresh, successful_fold_plan};

verus! {

pub fn a_confirmed_fold_expires_at_the_interval(enabled: bool, age: Option<u64>, streaming: bool) {
    let current = confirmed_fold_is_fresh(enabled, age, streaming);
    let live = confirmed_fold_is_fresh(true, Some(4), true);
    let old = confirmed_fold_is_fresh(true, Some(5), true);
    let disabled = confirmed_fold_is_fresh(false, Some(3), true);
    assert((current ==> enabled && age is Some && age->Some_0 < 300 && (streaming ==> age->Some_0 < 5)) && live && !old && !disabled); // checks confirmed_fold_freshness_rule with a_confirmed_fold_expires_at_the_interval in fold_plans_preserve_exact_age_and_capacity
}

pub fn successful_fold_refreshes_existing_entries(enabled: bool, count: usize) {
    let plan = successful_fold_plan(enabled, count);
    let available = successful_fold_plan(true, 4095);
    let full = successful_fold_plan(true, 4096);
    let disabled = successful_fold_plan(false, 0);
    assert((plan is ClearFailuresThenInsertFold ==> enabled && count < 4096) && available is ClearFailuresThenInsertFold && full is ClearFailuresThenRefreshExistingFold && disabled is ClearFailures); // checks successful_fold_plan_rule with successful_fold_refreshes_existing_entries in fold_plans_preserve_exact_age_and_capacity
}

} // verus!
