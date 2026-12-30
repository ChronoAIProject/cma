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

}
