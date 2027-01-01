verus! {

pub open spec fn inspection_parking_rule(enabled: bool, owned: bool, result: bool) -> bool {
    result <==> enabled && owned
}

#[verifier::prophetic]
pub open spec fn inspection_park_commit_rule<I, E, X, F: FnOnce(E) -> X>(
    id: I, resolution: CommitResolution<E>, failed: F, answer: Result<Option<Option<ParkedCommit<I, E>>>, X>,
) -> bool {
    match resolution {
        CommitResolution::Committed => answer == Ok::<Option<Option<ParkedCommit<I, E>>>, X>(Some(Some(ParkedCommit::Stored(id)))),
        CommitResolution::Retry(_) => answer == Ok::<Option<Option<ParkedCommit<I, E>>>, X>(None),
        CommitResolution::Unknown(error) => answer == Ok::<Option<Option<ParkedCommit<I, E>>>, X>(Some(Some(ParkedCommit::Unknown { id, error }))),
        CommitResolution::Failed(error) => answer matches Err(refusal) && failed.ensures((error,), refusal),
    }
}

#[verifier::prophetic]
pub open spec fn inspection_park_unknown_rule<I, F: FnOnce() -> OwnershipError>(
    owned: Result<(), OwnershipError>, recorded: bool, id: I, unknown: F, result: Result<Option<I>, OwnershipError>,
) -> bool {
    match owned {
        Err(OwnershipError::Stale) => result == Ok::<Option<I>, OwnershipError>(None),
        Err(error) => result == Err::<Option<I>, OwnershipError>(error),
        Ok(_) => if recorded {
            result == Ok::<Option<I>, OwnershipError>(Some(id))
        } else {
            result matches Err(error) && unknown.ensures((), error)
        },
    }
}

} // verus!
