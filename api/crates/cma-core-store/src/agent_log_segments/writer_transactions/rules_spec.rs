verus! {

pub open spec fn writer_commit_result_rule<E>(outcome: CommitResolution<E>, result: CommitResult<E>) -> bool {
    match result {
        CommitResult::Stored => outcome is Committed,
        CommitResult::Unknown => outcome is Unknown,
        CommitResult::Conflict => outcome is Retry,
        CommitResult::Failed(error) => outcome == CommitResolution::Failed(error),
    }
}

}
