verus! {

pub open spec fn retained_readback_replay_rule<T, E>(
    compared: Option<(bool, Option<bool>)>, value: T, original_error: E,
    result: Result<Confirmed<T>, E>,
) -> bool {
    let confirmed = retained_permit_commit_rule(compared, true);
    result == if confirmed { Ok(Confirmed::Replayed(value)) } else { Err(original_error) }
}

pub open spec fn staged_write_rule<T, E>(
    staged: Result<Confirmed<T>, E>, step: StagedWrite<T, E>,
) -> bool {
    match step {
        StagedWrite::Commit(value) => staged == Ok::<Confirmed<T>, E>(Confirmed::Applied(value)),
        StagedWrite::Abort(kept) => kept == staged && !(staged is Ok && staged->Ok_0 is Applied),
    }
}

pub open spec fn staged_terminal_rule<T, E>(
    staged: Result<Confirmed<()>, E>, terminal: Option<T>, step: StagedTerminal<T, E>,
) -> bool {
    match (staged, terminal) {
        (Ok(Confirmed::Applied(())), Some(value)) => step == StagedTerminal::Commit(value),
        (kept, _) => step == StagedTerminal::Abort(kept),
    }
}

pub open spec fn settled_commit_rule<E>(commit: CommitResolution<E>, settled: SettledCommit<E>) -> bool {
    match commit {
        CommitResolution::Committed => settled is Applied,
        CommitResolution::Unknown(error) => settled == SettledCommit::ReadBack(error),
        CommitResolution::Retry(error) => settled == SettledCommit::Unavailable(error),
        CommitResolution::Failed(error) => settled == SettledCommit::Unavailable(error),
    }
}

pub open spec fn retained_permit_commit_rule(
    compared: Option<(bool, Option<bool>)>,
    confirmed: bool,
) -> bool {
    confirmed == (compared is None
        || (compared->Some_0.0 && compared->Some_0.1 != Some(false)))
}

} // verus!
