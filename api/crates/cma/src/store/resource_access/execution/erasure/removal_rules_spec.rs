verus! {

pub open spec fn erasure_abort_removal_rule<T, E>(result: &Result<T, E>, abort: bool) -> bool {
    abort == (result is Err)
}

pub open spec fn erasure_companion_commit_rule<E, T>(
    outcome: CommitResolution<E>, removed: T, confirmed: Option<T>,
) -> bool {
    confirmed == if outcome is Committed { Some(removed) } else { None }
}

}
