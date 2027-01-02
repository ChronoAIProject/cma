verus! {

pub open spec fn admission_retry_delay_rule(attempt: usize, result: Option<u64>) -> bool {
    let doubling = seq![1u64, 2u64, 4u64, 8u64, 16u64];
    &&& (result is None <==> attempt == 0)
    &&& (1 <= attempt < 6 ==> result == Some(doubling[attempt as int - 1]))
    &&& (attempt >= 6 ==> result == Some(32u64))
}

pub open spec fn admission_retry_detail_rule(last: Option<&str>, result: &str) -> bool {
    match last {
        Some(detail) => result@ == detail@,
        None => result@ == "no driver result"@,
    }
}

pub open spec fn claimed_removal_open_result<S, E>(
    observed: Result<S, (E, bool)>, action: ClaimedRemovalOpen<S, E>,
) -> bool {
    match action {
        ClaimedRemovalOpen::Opened(scope) => observed == Ok(scope),
        ClaimedRemovalOpen::Retry(error) => observed matches Err((original, transient)) && transient && original == error,
        ClaimedRemovalOpen::Unavailable(error) => observed matches Err((original, transient)) && !transient && original == error,
    }
}

pub open spec fn claimed_removal_apply_result<W, D, E>(
    observed: Result<W, ClaimedRemovalFault<D, E>>, action: ClaimedRemovalApply<W, D, E>,
) -> bool {
    match action {
        ClaimedRemovalApply::Commit(workspace) => observed == Ok(workspace),
        ClaimedRemovalApply::AbortDomain(error) => observed == Err(ClaimedRemovalFault::Domain(error)),
        ClaimedRemovalApply::AbortRetry(error) => observed == Err(ClaimedRemovalFault::Retry(error))
            || (observed matches Err(ClaimedRemovalFault::Driver { error: original, transient }) && transient && original == error),
        ClaimedRemovalApply::AbortUnavailable(error) => observed matches Err(ClaimedRemovalFault::Driver { error: original, transient }) && !transient && original == error,
    }
}

pub open spec fn claimed_removal_commit_result<E>(
    observed: CommitResolution<E>, action: ClaimedRemovalCommit<E>,
) -> bool {
    match action {
        ClaimedRemovalCommit::Return => observed is Committed,
        ClaimedRemovalCommit::Retry(error) => observed == CommitResolution::Retry(error),
        ClaimedRemovalCommit::Reconcile(error) => observed == CommitResolution::Unknown(error),
        ClaimedRemovalCommit::Unavailable(error) => observed == CommitResolution::Failed(error),
    }
}

pub open spec fn claimed_removal_readback_result<W, E, R>(
    workspace: W, unknown: E, observed: Result<bool, R>,
    result: Result<W, ClaimedRemovalReadbackError<E, R>>,
) -> bool {
    match result {
        Ok(actual) => actual == workspace && (observed matches Ok(exact) && exact),
        Err(ClaimedRemovalReadbackError::Unknown(error)) => error == unknown && (observed matches Ok(exact) && !exact),
        Err(ClaimedRemovalReadbackError::Read(error)) => observed == Err(error),
    }
}

pub open spec fn claimed_removal_outcome_result<E>(
    observed: ClaimedOfflineRemoval<E>, result: Result<bool, E>,
) -> bool {
    match observed {
        ClaimedOfflineRemoval::Observed(status) => result matches Ok(removed) && (removed <==> status is Removed),
        ClaimedOfflineRemoval::ParentNotReady => result matches Ok(removed) && !removed,
        ClaimedOfflineRemoval::Failed(error) => result == Err(error),
    }
}

}
