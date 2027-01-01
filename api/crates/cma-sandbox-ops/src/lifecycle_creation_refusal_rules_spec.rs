verus! {

pub open spec fn lifecycle_creation_refusal_rule(
    failure: LifecycleAdmissionFailure<'_>, result: LifecycleCreationRefusal,
) -> bool {
    let conflict = match failure {
        LifecycleAdmissionFailure::Store(error) => *error is RevisionConflict,
        _ => false,
    };
    match result {
        LifecycleCreationRefusal::AdmissionPaused => failure is AdmissionPaused,
        LifecycleCreationRefusal::HomeCapacity => failure is HomeCapacity,
        LifecycleCreationRefusal::Conflict(text) =>
            conflict && text@ == "idempotency key was already used for a different lifecycle request"@,
        LifecycleCreationRefusal::Unavailable =>
            !(failure is AdmissionPaused || failure is HomeCapacity || conflict),
    }
}

}
