verus! {

pub open spec fn retained_readback_replay_rule<T, E>(
    compared: Option<(bool, Option<bool>)>, value: T, original_error: E,
    result: Result<Confirmed<T>, E>,
) -> bool {
    let confirmed = retained_commit_authorized(compared);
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
    confirmed == retained_commit_authorized(compared)
}

pub open spec fn retained_commit_authorized(compared: Option<(bool, Option<bool>)>) -> bool {
    compared is None
        || (compared matches Some((same, accepted)) && same
            && !(accepted matches Some(stored) && !stored))
}

pub open spec fn revive_terminal_commit_rule(
    expected: Option<ReviveTerminalBinding<'_>>, stored: ReviveTerminalWitness<'_>, confirmed: bool,
) -> bool {
    let other_fields = expected matches Some(write)
        && stored.receipt_fields == 2
        && stored.lease_fence == Some(write.lease_fence)
        && stored.receipt_fence == Some(write.receipt_fence)
        && (stored.sandbox matches Some(id) && id@ == write.sandbox@)
        && (stored.operation matches Some(id) && id@ == write.operation@)
        && (stored.kind matches Some(kind) && kind@ == write.kind@)
        && (stored.fingerprint matches Some(fingerprint) && fingerprint@ == write.fingerprint@)
        && (stored.status matches Some(status) && status@ == write.status@)
        && (stored.committed_phase matches Some(phase) && phase@ == write.phase@)
        && (stored.lease_phase matches Some(phase) && phase@ == write.phase@);
    let mirrored_status = expected matches Some(write)
        && (stored.record_status matches Some(status) && status@ == write.status@);
    confirmed <==> (other_fields && mirrored_status)
}

} // verus!
