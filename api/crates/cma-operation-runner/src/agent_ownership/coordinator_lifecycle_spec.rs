verus! {

pub open spec fn stop_admission_revocation_result(contains_failures: bool, result: Option<&str>) -> bool {
    &&& (result is Some <==> contains_failures)
    &&& (result matches Some(reason) ==> reason@ == "manager_drain"@)
}

pub open spec fn lifecycle_stop_result(phase: Lifecycle, next: Option<Lifecycle>) -> bool {
    &&& (next is Some <==> phase is Serving)
    &&& (next is Some ==> next == Some(Lifecycle::Draining))
}

pub open spec fn lifecycle_drain_admission_result(
    outcome: &Result<(), OwnershipError>, action: DrainAdmission,
) -> bool {
    action is FailBeforeDrain <==> outcome is Err
}

pub open spec fn late_grant_read_result<A>(polling: bool, authority: &Option<A>, result: bool) -> bool {
    result <==> polling && authority is None
}

pub open spec fn custody_error_result(
    current: Option<OwnershipError>, next: OwnershipError, result: OwnershipError,
) -> bool {
    let replace = current is None || (current->Some_0 is Unavailable && !(next is Unavailable));
    &&& (replace ==> result == next)
    &&& (!replace ==> result == current->Some_0)
}

pub open spec fn acquisition_finish_mode_result(
    skip_busy_agents: bool, result: AcquisitionFinishMode,
) -> bool {
    result is Poll <==> skip_busy_agents
}

pub open spec fn acquisition_finish_result<E>(
    mode: AcquisitionFinishMode, remaining: bool, error: Option<E>, result: AcquisitionFinish<E>,
) -> bool {
    &&& (result is Failed <==> error is Some)
    &&& (result matches AcquisitionFinish::Failed(reason) ==> error == Some(reason))
    &&& (result is Unresolved <==> error is None && mode is Drain && remaining)
}

pub open spec fn drain_registration_result<R>(
    registered: bool, observed: Option<&Option<R>>, result: DrainRegistration,
) -> bool {
    &&& (result is WaitForActivation <==> !registered && observed is None)
    &&& (result is CompleteUnregistered <==> !registered && (observed matches Some(slot) && *slot is Some))
}

pub open spec fn drain_maintenance_result(policy: MaintenancePolicy, result: bool) -> bool {
    result <==> !(policy is ContainFailures)
}

pub open spec fn drain_membership_result<M>(
    observed: Result<M, OwnershipError>, result: DrainMembership<M>,
) -> bool {
    &&& (result is Confirm <==> observed is Ok)
    &&& (result matches DrainMembership::Confirm(membership) ==> observed == Ok(membership))
    &&& (result is ReadMembership <==> observed matches Err(OwnershipError::Unavailable(_)))
    &&& (result matches DrainMembership::Refuse(error) ==> observed == Err(error))
}

}
