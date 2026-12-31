use cma_operation_runner::agent_ownership::{MaintenancePolicy, PROTOCOL_VERSION};
use cma_operation_runner::configuration::{
    initial_manager_member, lifecycle_admission_shutdown, lifecycle_registration_outcome,
    manager_activation_action, manager_confirmation_is_current, manager_drain_lifecycle, manager_failure_action,
    manager_maintenance_policy, manager_ready_action, manager_registration_input,
    manager_registration_plan, LifecycleAdmissionShutdown, ManagerActivationObservation,
    ManagerFailureObservation, ManagerReadyObservation, ManagerRegistrationDependency,
    ManagerRegistrationPlan,
};
use vstd::string::StringSliceAdditionalSpecFns as _;

verus! {

pub fn check_manager_registration_plan(contains_failures: bool, receiver_only: bool) {
    let plan = manager_registration_plan(contains_failures, receiver_only);
    let both_flags = manager_registration_plan(true, true);
    let legacy_only = manager_registration_plan(false, true);
    let ghost exact = plan.contains_failures == contains_failures
        && (plan.enable_legacy_receiver_containment <==> !contains_failures && receiver_only);
    assert(exact && both_flags.contains_failures && !both_flags.enable_legacy_receiver_containment && legacy_only.enable_legacy_receiver_containment); // checks manager_registration_plan_result with check_manager_registration_plan in configuration::manager_registration_preserves_both_containment_flags
}

pub fn check_manager_maintenance_policy(plan: &ManagerRegistrationPlan) {
    let policy = manager_maintenance_policy(plan);
    assert((policy is ContainFailures) == plan.contains_failures); // checks manager_maintenance_policy_result with check_manager_maintenance_policy in configuration::configured_registration_applies_containment_only_after_success
    let both_flags = ManagerRegistrationPlan { contains_failures: true, enable_legacy_receiver_containment: true };
    let combined = manager_maintenance_policy(&both_flags);
    assert(combined is ContainFailures);
    let legacy = ManagerRegistrationPlan { contains_failures: false, enable_legacy_receiver_containment: true };
    let receiver_only = manager_maintenance_policy(&legacy);
    assert(receiver_only is Legacy);
}

pub fn check_manager_registration_input(value: Option<u64>, dependency: ManagerRegistrationDependency) {
    let actual = manager_registration_input(value, dependency);
    assert(value matches Some(payload) ==> actual == Ok(payload));
    let present = manager_registration_input(Some(17u64), ManagerRegistrationDependency::InstanceIdentity);
    assert(present == Ok(17u64));
    let missing_store = manager_registration_input(None::<u64>, ManagerRegistrationDependency::OwnershipStore);
    assert(missing_store matches Err(error) && error@ == "ownership store is missing"@); // checks manager_registration_input_result with check_manager_registration_input in configuration::registration_requires_store_before_identity
    let missing_identity = manager_registration_input(None::<u64>, ManagerRegistrationDependency::InstanceIdentity);
    assert(missing_identity matches Err(error) && error@ == "instance identity is missing"@);
    assert(actual is Err <==> value is None);
}

pub fn check_initial_manager_member(instance: String, relay: String, capacity: u32) {
    let member = initial_manager_member(instance, relay, capacity);
    assert(member.max_owned_agents == capacity); // checks initial_manager_member_result with check_initial_manager_member in configuration::registration_requires_store_before_identity
    assert(member.instance_id@ == instance@ && member.relay_address@ == relay@);
    assert(member.protocol == PROTOCOL_VERSION && member.expires_at_ms == 0);
    assert(member.owned_agents == 0 && !member.draining);
    let zero = initial_manager_member("manager".to_string(), "relay".to_string(), 0);
    assert(zero.instance_id@ == "manager"@ && zero.relay_address@ == "relay"@);
    assert(zero.max_owned_agents == 0 && zero.protocol == 1);
}

pub fn check_manager_drain_lifecycle(registered: Option<u64>) {
    let result = manager_drain_lifecycle(registered);
    assert(registered matches Some(lifecycle) ==> result == Ok(lifecycle));
    assert(result is Ok <==> registered is Some);
    let present = manager_drain_lifecycle(Some(17u64));
    assert(present == Ok(17u64));
    let missing = manager_drain_lifecycle(None::<u64>);
    assert(missing matches Err(error) && error@ == "Agent Manager lifecycle drain is missing"@); // checks manager_drain_lifecycle_result with check_manager_drain_lifecycle in configuration::drain_samples_time_only_with_a_registered_lifecycle
}

pub fn check_lifecycle_registration(installed: Result<(), usize>) {
    let result = lifecycle_registration_outcome(installed);
    assert(result is Ok <==> installed is Ok);
    let first = lifecycle_registration_outcome(Ok::<(), usize>(()));
    assert(first == Ok(()));
    let duplicate = lifecycle_registration_outcome(Err(11usize));
    assert(duplicate matches Err(error) && error@ == "Agent Manager lifecycle already registered"@); // checks lifecycle_registration_result with check_lifecycle_registration in configuration::lifecycle_registration_keeps_the_first_value
}

pub fn check_lifecycle_admission_shutdown(lifecycle: Option<u64>) {
    let action = lifecycle_admission_shutdown(lifecycle);
    assert(lifecycle matches Some(stored) ==> action == LifecycleAdmissionShutdown::Close(stored)); // checks lifecycle_admission_shutdown_result with check_lifecycle_admission_shutdown in configuration::admission_shutdown_reads_lifecycle_after_stopping_coordinator
    let present = lifecycle_admission_shutdown(Some(17u64));
    assert(present == LifecycleAdmissionShutdown::Close(17u64));
    let absent = lifecycle_admission_shutdown(None::<u64>);
    assert(absent is NoLifecycle);
}

pub fn check_manager_ready(observed: ManagerReadyObservation) {
    let stopped = manager_ready_action(ManagerReadyObservation::Serving(false));
    assert(stopped is NotReady); // checks manager_ready_result with check_manager_ready in configuration::manager_ready_and_failure_keep_the_observation_order
    let serving = manager_ready_action(ManagerReadyObservation::Serving(true));
    assert(serving is ReadCoordinator);
    let result = manager_ready_action(observed);
    assert(result is Ready <==> observed matches ManagerReadyObservation::Coordinator(true));
}

pub fn check_manager_confirmation(duration: u128) {
    let equal = manager_confirmation_is_current(0);
    assert(equal);
    let stale = manager_confirmation_is_current(1);
    assert(!stale); // checks manager_confirmation_result with check_manager_confirmation in configuration::manager_ready_and_failure_keep_the_observation_order
    let result = manager_confirmation_is_current(duration);
    assert(duration > 1 ==> !result);
}

pub fn check_manager_failure(observed: ManagerFailureObservation) {
    let draining = manager_failure_action(ManagerFailureObservation::Draining(true));
    assert(draining is Wait); // checks manager_failure_result with check_manager_failure in configuration::manager_ready_and_failure_keep_the_observation_order
    let unavailable = manager_failure_action(ManagerFailureObservation::Ready(false));
    assert(unavailable is ReadDraining);
    let result = manager_failure_action(observed);
    assert(observed matches ManagerFailureObservation::Draining(false) ==> result is Fail);
}

pub fn check_manager_activation(observed: ManagerActivationObservation) {
    let retained = manager_activation_action(ManagerActivationObservation::SupervisorPresent(true));
    assert(retained is Publish); // checks manager_activation_result with check_manager_activation in configuration::activation_checks_the_live_membership_before_publishing
    let missing = manager_activation_action(ManagerActivationObservation::Lifecycle(false));
    assert(missing is MissingLifecycle);
    let expired = manager_activation_action(ManagerActivationObservation::Ready(false));
    assert(expired is MembershipExpired);
    let actual = manager_activation_action(observed);
    assert(observed matches ManagerActivationObservation::SupervisorPresent(false) ==> actual is SpawnAndPublish);
}

}
