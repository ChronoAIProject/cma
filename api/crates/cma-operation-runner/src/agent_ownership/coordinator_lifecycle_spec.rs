verus! {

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

}
