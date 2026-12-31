use cma_operation_runner::configuration::manager_registration_plan;

verus! {

pub fn check_manager_registration_plan(contains_failures: bool, receiver_only: bool) {
    let plan = manager_registration_plan(contains_failures, receiver_only);
    let both_flags = manager_registration_plan(true, true);
    let legacy_only = manager_registration_plan(false, true);
    let ghost exact = plan.contains_failures == contains_failures
        && (plan.enable_legacy_receiver_containment <==> !contains_failures && receiver_only);
    assert(exact && both_flags.contains_failures && !both_flags.enable_legacy_receiver_containment && legacy_only.enable_legacy_receiver_containment); // checks manager_registration_plan_result with check_manager_registration_plan in configuration::manager_registration_preserves_both_containment_flags
}

}
