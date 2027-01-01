verus! {

pub open spec fn checkpoint_schema_rule(version: i64, known: bool) -> bool {
    known == (version == 1)
}

pub open spec fn checkpoint_publication_confirmed_rule(
    sandbox_matches: bool, checkpoint_matches: Option<bool>, confirmed: bool,
) -> bool {
    confirmed == (sandbox_matches && checkpoint_matches == Some(true))
}

pub open spec fn checkpoint_attempt_next_rule<M, E, X, T, W>(
    end: CheckpointAttemptEnd<M, E, X, T, W>, next: CheckpointAttemptNext<M, E, X, T, W>,
) -> bool {
    match end {
        CheckpointAttemptEnd::NeedMembers(members) => next == CheckpointAttemptNext::<M, E, X, T, W>::Admit(members),
        CheckpointAttemptEnd::Refused(error) => next == CheckpointAttemptNext::<M, E, X, T, W>::Refused(error),
        CheckpointAttemptEnd::Driver { transient: true, error } => next == CheckpointAttemptNext::<M, E, X, T, W>::Again(error),
        CheckpointAttemptEnd::Driver { transient: false, error } => next == CheckpointAttemptNext::<M, E, X, T, W>::Unpublished(error),
        CheckpointAttemptEnd::Sent { outcome, at, written } => match outcome {
            CommitResolution::Committed => next == CheckpointAttemptNext::<M, E, X, T, W>::Published(written),
            CommitResolution::Retry(error) => next == CheckpointAttemptNext::<M, E, X, T, W>::Again(error),
            CommitResolution::Unknown(error) => match at {
                Some(at) => next == CheckpointAttemptNext::<M, E, X, T, W>::Read { error, at, written },
                None => next == CheckpointAttemptNext::<M, E, X, T, W>::Unreadable(error),
            },
            CommitResolution::Failed(error) => next == CheckpointAttemptNext::<M, E, X, T, W>::Unavailable(error),
        },
    }
}

pub open spec fn checkpoint_refusal_compared_rule(
    duplicate: bool, conflict: bool, nonblocking: bool, compared: bool,
) -> bool {
    compared == (duplicate || (nonblocking && conflict))
}

pub open spec fn checkpoint_refusal_answer_rule<E>(
    refusal: E, stored: Result<bool, E>, answer: Result<(), E>,
) -> bool {
    match answer {
        Ok(()) => stored == Ok::<bool, E>(true),
        Err(error) => (stored == Ok::<bool, E>(false) && error == refusal)
            || stored == Err::<bool, E>(error),
    }
}

pub open spec fn checkpoint_archive_evicted_rule(
    held: &str, latest: Option<&str>, previous: Option<&str>, evicted: bool,
) -> bool {
    let newest = latest is Some && latest->0@ == held@;
    let older = previous is Some && previous->0@ == held@;
    evicted == (!newest && !older)
}

/// The current history holds an archive here, and the next one names it in neither place.
pub open spec fn archive_left(held: Option<&str>, latest: Option<&str>, previous: Option<&str>) -> bool {
    &&& held is Some
    &&& !(latest is Some && latest->0@ == held->0@)
    &&& !(previous is Some && previous->0@ == held->0@)
}

pub open spec fn checkpoint_archives_evicted_rule(
    older: Option<&str>, newer: Option<&str>, latest: Option<&str>, previous: Option<&str>, evicted: Seq<HeldArchive>,
) -> bool {
    let first = if archive_left(older, latest, previous) { seq![HeldArchive::Previous] } else { Seq::empty() };
    let second = if archive_left(newer, latest, previous) { seq![HeldArchive::Latest] } else { Seq::empty() };
    evicted =~= first + second
}

}
