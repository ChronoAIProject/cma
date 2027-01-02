verus! {

pub open spec fn artifact_store_failure_case<T>(failure: ArtifactStoreFailure, cases: ArtifactStoreFailureCases<T>, result: T) -> bool {
    &&& (failure is NotFound ==> result == cases.not_found)
    &&& (failure is Conflict ==> result == cases.conflict)
    &&& (failure is Corrupt ==> result == cases.corrupt)
    &&& (failure is Unavailable ==> result == cases.unavailable)
    &&& (failure is Capacity ==> result == cases.capacity)
    &&& (failure is Invalid ==> result == cases.invalid)
    &&& (failure is IdempotencyConflict ==> result == cases.idempotency_conflict)
}

}
