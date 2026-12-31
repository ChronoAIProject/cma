verus! {

/// The home is read in one way only.
#[verifier::prophetic]
pub open spec fn single_home<E, F: FnOnce() -> Result<Option<bool>, E>>(home: F) -> bool {
    forall |one: Result<Option<bool>, E>, other: Result<Option<bool>, E>|
        #[trigger] home.ensures((), one) && #[trigger] home.ensures((), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn ledger_retention_rule<E, F: FnOnce() -> Result<Option<bool>, E>>(
    marked: bool, home: F, held: Result<bool, E>,
) -> bool {
    match held {
        Ok(true) => marked || home.ensures((), Ok(Some(false))),
        Ok(false) => !marked && (home.ensures((), Ok(None)) || home.ensures((), Ok(Some(true)))),
        Err(error) => !marked && home.ensures((), Err(error)),
    }
}

/// The domain check has one verdict for this value.
#[verifier::prophetic]
pub open spec fn single_verdict<T, F: Fn(&T) -> bool>(valid: F, value: &T) -> bool {
    forall |one: bool, other: bool| #[trigger] valid.ensures((value,), one) && #[trigger] valid.ensures((value,), other)
        ==> one == other
}

#[verifier::prophetic]
pub open spec fn ledger_marker_rule<T, F: Fn(&T) -> bool>(
    stored: StoredMarker<T>, valid: F, read: Result<Option<T>, MarkerRefusal>,
) -> bool {
    match stored {
        StoredMarker::Absent => read == Ok::<Option<T>, MarkerRefusal>(None),
        StoredMarker::Malformed => read == Err::<Option<T>, MarkerRefusal>(MarkerRefusal::Malformed),
        StoredMarker::Decoded(value) => {
            ||| read == Ok::<Option<T>, MarkerRefusal>(Some(value)) && valid.ensures((&value,), true)
            ||| read == Err::<Option<T>, MarkerRefusal>(MarkerRefusal::Invalid) && valid.ensures((&value,), false)
        },
    }
}

pub open spec fn ledger_progress_start_rule(start: &ProgressStart, starts: bool) -> bool {
    starts == (start == ProgressStart {
        valid: true, revision: 1, fence: 1, sweep: 1,
        pending: false, page: false, cursor: false, acknowledged: false, complete: false,
    })
}

#[verifier::prophetic]
pub open spec fn ledger_hold_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    current: Option<&'a T>, initial: &'a T, equal: F, step: HoldStep,
) -> bool {
    match (step, current) {
        (HoldStep::Write, None) => true,
        (HoldStep::Kept, Some(current)) => equal.ensures((current, initial), true),
        (HoldStep::Conflict, Some(current)) => equal.ensures((current, initial), false),
        _ => false,
    }
}

#[verifier::prophetic]
pub open spec fn ledger_progress_change_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    next: &'a T, current: &'a T, equal: F, changes: bool,
) -> bool {
    equal.ensures((next, current), !changes)
}

}
