use cma_operation_runner::configuration::{
    manager_confirmation_is_current, manager_failure_action, manager_ready_action,
    manager_registration_plan, observe_manager_failure, observe_manager_ready,
    ManagerFailureAction, ManagerFailureObservation, ManagerReadyAction, ManagerReadyObservation,
    ManagerRegistrationPlan,
};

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

#[test]
fn manager_ready_and_failure_keep_the_observation_order() {
    assert!(!observe_manager_ready(false, || panic!(
        "closed admission must skip readiness"
    )));
    assert!(!observe_manager_failure(true, || panic!(
        "ready coordinator must skip drain read"
    )));
    let mut reads = Vec::new();
    assert!(!observe_manager_ready(true, || {
        reads.push("coordinator");
        false
    }));
    assert!(!observe_manager_failure(false, || {
        reads.push("draining");
        true
    }));
    assert!(observe_manager_failure(false, || {
        reads.push("not_draining");
        false
    }));
    assert_eq!(reads, ["coordinator", "draining", "not_draining"]);

    for (observation, action) in [
        (
            ManagerReadyObservation::Serving(false),
            ManagerReadyAction::NotReady,
        ),
        (
            ManagerReadyObservation::Serving(true),
            ManagerReadyAction::ReadCoordinator,
        ),
        (
            ManagerReadyObservation::Coordinator(false),
            ManagerReadyAction::NotReady,
        ),
        (
            ManagerReadyObservation::Coordinator(true),
            ManagerReadyAction::Ready,
        ),
    ] {
        assert_eq!(manager_ready_action(observation), action);
    }
    assert!(manager_confirmation_is_current(0));
    assert!(!manager_confirmation_is_current(1));
    assert!(!manager_confirmation_is_current(u128::MAX));
    for (observation, action) in [
        (
            ManagerFailureObservation::Ready(false),
            ManagerFailureAction::ReadDraining,
        ),
        (
            ManagerFailureObservation::Ready(true),
            ManagerFailureAction::Wait,
        ),
        (
            ManagerFailureObservation::Draining(false),
            ManagerFailureAction::Fail,
        ),
        (
            ManagerFailureObservation::Draining(true),
            ManagerFailureAction::Wait,
        ),
    ] {
        assert_eq!(manager_failure_action(observation), action);
    }
}
