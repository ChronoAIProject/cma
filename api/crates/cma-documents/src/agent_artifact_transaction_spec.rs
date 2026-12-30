verus! {

pub open spec fn artifact_publication_body_retry_result(transient: bool, duplicate: bool, result: bool) -> bool {
    result == set![transient, duplicate].contains(true)
}

pub open spec fn artifact_publication_commit_result<T>(
    state: CommitState,
    staged: T,
    result: Result<Option<T>, DocumentError>,
) -> bool {
    match result {
        Ok(Some(record)) => state is Committed && record == staged,
        Ok(None) => state is Retry,
        Err(error) => error == DocumentError::Unavailable && (state is Unknown || state is Failed),
    }
}

}
