verus! {

pub open spec fn without_value<T>(confirmed: Confirmed<T>) -> Confirmed<()> {
    match confirmed {
        Confirmed::Applied(_) => Confirmed::Applied(()),
        Confirmed::Replayed(_) => Confirmed::Replayed(()),
        Confirmed::StaleFence => Confirmed::StaleFence,
        Confirmed::Superseded => Confirmed::Superseded,
    }
}

pub open spec fn startup_confirmed_value_rule<T>(confirmed: Confirmed<()>, value: T, carried: Confirmed<T>) -> bool {
    match confirmed {
        Confirmed::Applied(_) => carried == Confirmed::Applied(value),
        Confirmed::Replayed(_) => carried == Confirmed::Replayed(value),
        Confirmed::StaleFence => carried is StaleFence,
        Confirmed::Superseded => carried is Superseded,
    }
}

#[verifier::prophetic]
pub open spec fn startup_write_end_rule<T, D, E, F: FnOnce(&E) -> bool>(
    written: Result<Confirmed<T>, E>, transient: F, end: ScopeAnswer<WriteEnd<T, D, E>>,
) -> bool {
    match written {
        Ok(Confirmed::Applied(value)) => end == ScopeAnswer::IfCurrent {
            current: WriteEnd::<T, D, E>::Commit(value),
            lapsed: WriteEnd::<T, D, E>::Abort(Ok(Some(Settled::Lapsed))),
        },
        Ok(refused) => end == ScopeAnswer::Final(WriteEnd::<T, D, E>::Abort(Ok(Some(Settled::Known(without_value(refused)))))),
        Err(error) => {
            ||| end == ScopeAnswer::Final(WriteEnd::<T, D, E>::Abort(Ok(None))) && transient.ensures((&error,), true)
            ||| end == ScopeAnswer::Final(WriteEnd::<T, D, E>::Abort(Err(error))) && transient.ensures((&error,), false)
        },
    }
}

pub open spec fn startup_commit_end_rule<T, D>(
    written: T, commit: Option<CommitResolution<D>>, end: Result<Option<Settled<T, D>>, D>,
) -> bool {
    match commit {
        Some(CommitResolution::Committed) => end == Ok::<_, D>(Some(Settled::<T, D>::Committed(written))),
        Some(CommitResolution::Retry(_)) => end == Ok::<Option<Settled<T, D>>, D>(None),
        Some(CommitResolution::Failed(error)) => end == Err::<Option<Settled<T, D>>, D>(error),
        Some(CommitResolution::Unknown(error)) => end == Ok::<_, D>(Some(Settled::Unknown(written, Some(error)))),
        None => end == Ok::<_, D>(Some(Settled::<T, D>::Unknown(written, None))),
    }
}

pub open spec fn startup_final_commit_rule<D>(commit: CommitResolution<D>, end: Result<bool, D>) -> bool {
    match commit {
        CommitResolution::Committed => end == Ok::<bool, D>(true),
        CommitResolution::Retry(_) => end == Ok::<bool, D>(false),
        CommitResolution::Unknown(error) => end == Err::<bool, D>(error),
        CommitResolution::Failed(error) => end == Err::<bool, D>(error),
    }
}

pub open spec fn startup_read_end_rule<T, D, E>(read: Result<Option<Confirmed<T>>, E>, end: ReadEnd<T, D, E>) -> bool {
    match read {
        Ok(Some(Confirmed::Replayed(stored))) => end == ReadEnd::<T, D, E>::Commit(stored),
        Ok(Some(other)) => end == ReadEnd::<T, D, E>::Abort(Ok(Seen::Known(without_value(other)))),
        Ok(None) => end == ReadEnd::<T, D, E>::Abort(Ok(Seen::Absent)),
        Err(error) => end == ReadEnd::<T, D, E>::Abort(Err(error)),
    }
}

pub open spec fn startup_read_commit_rule<T, D>(stored: T, commit: Option<CommitResolution<D>>, seen: Seen<T, D>) -> bool {
    match commit {
        Some(CommitResolution::Committed) => seen == Seen::<T, D>::Stored(stored),
        Some(CommitResolution::Retry(error)) => seen == Seen::<T, D>::Unconfirmed(Some(error)),
        Some(CommitResolution::Unknown(error)) => seen == Seen::<T, D>::Unconfirmed(Some(error)),
        Some(CommitResolution::Failed(error)) => seen == Seen::<T, D>::Unconfirmed(Some(error)),
        None => seen == Seen::<T, D>::Unconfirmed(None),
    }
}

pub open spec fn startup_failed_answer_rule<D>(settled: Settled<(), D>, answer: FailedAnswer) -> bool {
    match settled {
        Settled::Committed(_) => answer == FailedAnswer::Known(Confirmed::Applied(())),
        Settled::Lapsed => answer == FailedAnswer::Known(Confirmed::Superseded),
        Settled::Known(known) => answer == if known is Superseded { FailedAnswer::ReadBack { commit_unknown: false } } else { FailedAnswer::Known(known) },
        Settled::Unknown(_, _) => answer == FailedAnswer::ReadBack { commit_unknown: true },
    }
}

/// A stored write replays while the operation is current. Every other answer is final.
pub open spec fn startup_failed_read_rule<D, E>(
    seen: Seen<(), D>, commit_unknown: bool, unanswered: Unanswered<E>, answer: ScopeAnswer<Result<Confirmed<()>, E>>,
) -> bool {
    let unconfirmed = Err::<Confirmed<()>, _>(unanswered.unconfirmed);
    match seen {
        Seen::Stored(_) => answer == ScopeAnswer::IfCurrent {
            current: Ok::<_, E>(Confirmed::Replayed(())),
            lapsed: Ok::<_, E>(Confirmed::Superseded),
        },
        Seen::Known(known) => answer == ScopeAnswer::Final(Ok::<_, E>(known)),
        Seen::Absent => answer == ScopeAnswer::Final(if commit_unknown { unconfirmed } else { Ok::<_, E>(Confirmed::Superseded) }),
        Seen::Expired => answer == ScopeAnswer::Final(if commit_unknown { unconfirmed } else { Err::<Confirmed<()>, _>(unanswered.conflict) }),
        Seen::Unconfirmed(_) => answer == ScopeAnswer::Final(unconfirmed),
    }
}

pub open spec fn startup_reserved_answer_rule<T, D>(settled: Settled<T, D>, answer: ScopeAnswer<Reserved<T>>) -> bool {
    match settled {
        Settled::Committed(stored) => answer == ScopeAnswer::IfCurrent { current: Reserved::Send(stored), lapsed: Reserved::Nothing },
        Settled::Unknown(sent, _) => answer == ScopeAnswer::Final(Reserved::ReadBack(sent)),
        _ => answer == ScopeAnswer::Final(Reserved::<T>::Nothing),
    }
}

pub open spec fn startup_reserved_read_rule<T, D>(seen: Seen<T, D>, answer: ScopeAnswer<Option<Option<T>>>) -> bool {
    match seen {
        Seen::Stored(stored) => answer == ScopeAnswer::IfCurrent { current: Some(Some(stored)), lapsed: Some(None::<T>) },
        Seen::Known(_) => answer == ScopeAnswer::Final(Some(None::<T>)),
        _ => answer == ScopeAnswer::Final(None::<Option<T>>),
    }
}

pub open spec fn startup_held_answer_rule<T, D>(settled: Settled<T, D>, answer: Result<Confirmed<()>, (T, Option<D>)>) -> bool {
    match settled {
        Settled::Committed(_) => answer == Ok::<_, (T, Option<D>)>(Confirmed::Applied(())),
        Settled::Lapsed => answer == Ok::<_, (T, Option<D>)>(Confirmed::Superseded),
        Settled::Known(known) => answer == Ok::<_, (T, Option<D>)>(known),
        Settled::Unknown(expected, error) => answer == Err::<Confirmed<()>, _>((expected, error)),
    }
}

pub open spec fn startup_held_read_rule<D>(seen: Seen<(), D>, answer: ScopeAnswer<Result<Option<Confirmed<()>>, D>>) -> bool {
    match seen {
        Seen::Stored(_) => answer == ScopeAnswer::IfCurrent {
            current: Ok::<_, D>(Some(Confirmed::Replayed(()))),
            lapsed: Ok::<_, D>(Some(Confirmed::Superseded)),
        },
        Seen::Known(known) => answer == ScopeAnswer::Final(Ok::<_, D>(Some(known))),
        Seen::Unconfirmed(Some(error)) => answer == ScopeAnswer::Final(Err::<Option<Confirmed<()>>, D>(error)),
        _ => answer == ScopeAnswer::Final(Ok::<Option<Confirmed<()>>, D>(None)),
    }
}

/// Without a value the wait did not end.
pub open spec fn startup_attempt_turn_rule(left_ns: Option<u128>, starts: bool) -> bool {
    starts <==> (left_ns matches Some(left) && left > 0)
}

pub open spec fn startup_step_stage_rule<T, E>(answer: Option<Result<T, E>>, stage: StepStage<T, E>) -> bool {
    match stage {
        StepStage::Ended(ended) => answer == Some(Ok::<T, E>(ended)),
        StepStage::Disarm(error) => answer == Some(Err::<T, E>(error)),
        StepStage::Quarantine => answer is None,
    }
}

} // verus!
