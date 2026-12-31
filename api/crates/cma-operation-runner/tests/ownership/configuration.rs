use cma_operation_runner::configuration::{manager_registration_plan, ManagerRegistrationPlan};

#[test]
fn manager_registration_preserves_both_containment_flags() {
    for (contains_failures, receiver_only, enable_legacy_receiver_containment) in [
        (false, false, false),
        (false, true, true),
        (true, false, false),
        (true, true, false),
    ] {
        assert_eq!(
            manager_registration_plan(contains_failures, receiver_only),
            ManagerRegistrationPlan {
                contains_failures,
                enable_legacy_receiver_containment,
            },
        );
    }
}
