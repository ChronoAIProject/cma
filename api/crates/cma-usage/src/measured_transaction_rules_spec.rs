verus! {
pub open spec fn measured_transaction_finish_rule<T, E>(
    commit: ProjectCommit<E>, staged: T, returned: Option<Result<T, E>>,
) -> bool {
    &&& (returned == Some(Ok(staged))) == (commit is Committed)
    &&& returned.is_none() == (commit is Retry)
    &&& (commit matches ProjectCommit::Failed(error) ==> returned == Some(Err(error)))
}

}
