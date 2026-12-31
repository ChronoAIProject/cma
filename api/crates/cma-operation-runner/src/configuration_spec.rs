verus! {

pub open spec fn manager_registration_plan_result(
    contains_failures: bool,
    receiver_only: bool,
    plan: ManagerRegistrationPlan,
) -> bool {
    &&& plan.contains_failures == contains_failures
    &&& (plan.enable_legacy_receiver_containment <==> !contains_failures && receiver_only)
}

}
