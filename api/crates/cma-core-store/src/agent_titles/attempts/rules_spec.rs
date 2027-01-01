verus! {

pub open spec fn title_attempt_next_rule<S, W, E, X, T>(
    end: TitleAttemptEnd<S, W, E, X, T>, next: TitleAttemptNext<S, W, E, T>,
) -> bool {
    match end {
        TitleAttemptEnd::Settled(answer) => next == TitleAttemptNext::<S, W, E, T>::Settled(answer),
        TitleAttemptEnd::Refused(error) => next == TitleAttemptNext::<S, W, E, T>::Refuse(error),
        TitleAttemptEnd::Driver { transient } => if transient { next is Again } else { next is Unavailable },
        TitleAttemptEnd::Sent { written, outcome, at } => match outcome {
            CommitResolution::Committed => next == TitleAttemptNext::<S, W, E, T>::Committed(written),
            CommitResolution::Retry(_) => next is Again,
            CommitResolution::Unknown(_) => match at {
                Some(at) => next == TitleAttemptNext::<S, W, E, T>::Prove { written, at },
                None => next is Unavailable,
            },
            CommitResolution::Failed(_) => next is Unavailable,
        },
    }
}

}
