use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn manager_registration_input_result<T>(
    value: Option<T>, dependency: ManagerRegistrationDependency, result: Result<T, &str>,
) -> bool {
    &&& (value matches Some(input) ==> result == Ok(input))
    &&& (value is None ==> (result matches Err(error) && {
        &&& (error@ == "ownership store is missing"@ <==> dependency is OwnershipStore)
        &&& (error@ == "instance identity is missing"@ <==> dependency is InstanceIdentity)
    }))
}

pub open spec fn initial_manager_member_result(instance_id: String, relay_address: String, capacity: u32, member: Member) -> bool {
    &&& member.instance_id@ == instance_id@
    &&& member.relay_address@ == relay_address@
    &&& member.protocol == PROTOCOL_VERSION
    &&& member.expires_at_ms == 0 && !member.draining
    &&& member.owned_agents == 0 && member.max_owned_agents == capacity
}

pub open spec fn manager_registration_plan_result(
    contains_failures: bool,
    receiver_only: bool,
    plan: ManagerRegistrationPlan,
) -> bool {
    &&& plan.contains_failures == contains_failures
    &&& (plan.enable_legacy_receiver_containment <==> !contains_failures && receiver_only)
}

pub open spec fn manager_ready_result(observed: ManagerReadyObservation, result: ManagerReadyAction) -> bool {
    &&& (result is ReadCoordinator <==> observed matches ManagerReadyObservation::Serving(true))
    &&& (result is Ready <==> observed matches ManagerReadyObservation::Coordinator(true))
    &&& (result is NotReady <==> (observed matches ManagerReadyObservation::Serving(false)
        || observed matches ManagerReadyObservation::Coordinator(false)))
}

pub open spec fn manager_maintenance_policy_result(plan: &ManagerRegistrationPlan, policy: MaintenancePolicy) -> bool {
    policy is ContainFailures <==> plan.contains_failures
}

pub open spec fn manager_drain_lifecycle_result<Lifecycle>(
    registered: Option<Lifecycle>, result: Result<Lifecycle, &str>,
) -> bool {
    &&& (registered matches Some(lifecycle) ==> result == Ok(lifecycle))
    &&& (registered is None ==> (result matches Err(error)
        && error@ == "Agent Manager lifecycle drain is missing"@))
}

pub open spec fn lifecycle_registration_result<Lifecycle>(
    installed: Result<(), Lifecycle>, result: Result<(), &str>,
) -> bool {
    &&& (installed is Ok ==> result == Ok(()))
    &&& (installed is Err ==> (result matches Err(error)
        && error@ == "Agent Manager lifecycle already registered"@))
}

pub open spec fn lifecycle_admission_shutdown_result<Lifecycle>(
    lifecycle: Option<Lifecycle>, action: LifecycleAdmissionShutdown<Lifecycle>,
) -> bool {
    &&& (action is NoLifecycle <==> lifecycle is None)
    &&& (lifecycle matches Some(registered) ==> action == LifecycleAdmissionShutdown::Close(registered))
}

pub open spec fn manager_confirmation_result(after_confirmation_ns: u128, result: bool) -> bool {
    result <==> !(after_confirmation_ns > 0)
}

pub open spec fn manager_failure_result(observed: ManagerFailureObservation, result: ManagerFailureAction) -> bool {
    &&& (result is ReadDraining <==> observed matches ManagerFailureObservation::Ready(false))
    &&& (result is Fail <==> observed matches ManagerFailureObservation::Draining(false))
    &&& (result is Wait <==> (observed matches ManagerFailureObservation::Ready(true)
        || observed matches ManagerFailureObservation::Draining(true)))
}

pub open spec fn manager_activation_result(observed: ManagerActivationObservation, result: ManagerActivationAction) -> bool {
    &&& (result is MissingLifecycle <==> observed matches ManagerActivationObservation::Lifecycle(false))
    &&& (result is Register <==> observed matches ManagerActivationObservation::Lifecycle(true))
    &&& (result is RegistrationFailed <==> observed matches ManagerActivationObservation::Registration(false))
    &&& (result is ReadReady <==> observed matches ManagerActivationObservation::Registration(true))
    &&& (result is MembershipExpired <==> observed matches ManagerActivationObservation::Ready(false))
    &&& (result is ReadSupervisor <==> observed matches ManagerActivationObservation::Ready(true))
    &&& (result is SpawnAndPublish <==> observed matches ManagerActivationObservation::SupervisorPresent(false))
    &&& (result is Publish <==> observed matches ManagerActivationObservation::SupervisorPresent(true))
}

}
