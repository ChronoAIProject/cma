verus! {

pub open spec fn custody_stage_result<E>(staged: Result<bool, E>, result: StageStep<E>) -> bool {
    match staged {
        Ok(ready) => if ready { result is Commit } else { result == StageStep::Abort(None) },
        Err(error) => result == StageStep::Abort(Some(error)),
    }
}

pub open spec fn custody_abort_result<E>(
    failure: Option<StageFailure<E>>,
    retry_available: bool,
    result: AbortStep<E>,
) -> bool {
    match failure {
        None | Some(StageFailure::Superseded) => result is Superseded,
        Some(StageFailure::Retryable(error)) => if retry_available {
            result is Retry
        } else {
            result == AbortStep::Failed(error)
        },
        Some(StageFailure::Failed(error)) => result == AbortStep::Failed(error),
    }
}

pub open spec fn custody_commit_result<E>(
    committed: CommitResolution<E>,
    retry_available: bool,
    result: CommitStep<E>,
) -> bool {
    match committed {
        CommitResolution::Committed => result is Applied,
        CommitResolution::Retry(error) => if retry_available {
            result is Retry
        } else {
            result == CommitStep::Failed(error)
        },
        CommitResolution::Unknown(error) => result == CommitStep::Readback(error),
        CommitResolution::Failed(error) => result == CommitStep::Failed(error),
    }
}

pub open spec fn custody_readback_result<E>(
    found: bool,
    unknown_error: E,
    result: Result<(), E>,
) -> bool {
    result == if found { Ok(()) } else { Err(unknown_error) }
}

}
