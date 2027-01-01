verus! {

pub open spec fn cleanup_tally_rule<E>(tally: CleanupTally<E>, step: Result<usize, E>, next: CleanupTally<E>) -> bool {
    match step {
        Ok(more) => {
            &&& next.first_failure == tally.first_failure
            &&& next.completed == if tally.completed + more <= usize::MAX { tally.completed + more } else { usize::MAX as int }
        },
        Err(failure) => {
            &&& next.completed == tally.completed
            &&& next.first_failure == if tally.first_failure is Some { tally.first_failure } else { Some(failure) }
        },
    }
}

pub open spec fn cleanup_answer_rule<E>(tally: CleanupTally<E>, answer: Result<usize, E>) -> bool {
    match tally.first_failure {
        Some(failure) => answer == Err::<usize, E>(failure),
        None => answer == Ok::<usize, E>(tally.completed),
    }
}

pub open spec fn fence_commit_rule<E>(outcome: &CommitResolution<E>, end: FenceCommit) -> bool {
    match outcome {
        CommitResolution::Committed => end is Kept,
        CommitResolution::Unknown(_) => end is Uncertain,
        CommitResolution::Retry(_) => end is Refused,
        CommitResolution::Failed(_) => end is Refused,
    }
}

pub open spec fn hold_row_rule(before: usize, pending: bool, named: bool, row: HoldRow) -> bool {
    &&& row is TooMany <==> before >= 1_000
    &&& row is Held <==> before < 1_000 && pending && named
}

}
