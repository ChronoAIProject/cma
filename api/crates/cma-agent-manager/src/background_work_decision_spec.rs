verus! {

pub open spec fn background_due_rule(wait_ns: u128, due: bool) -> bool {
    due == (wait_ns == 0)
}

pub open spec fn timed_outcome_rule<T, E, Timeout>(
    result: Result<Result<T, E>, Timeout>, outcome: TimedOutcome<T, E>,
) -> bool {
    match outcome {
        TimedOutcome::Finished(value) => result == Ok(value),
        TimedOutcome::TimedOut => result is Err,
    }
}

pub open spec fn jitter_sample_rule(millis: u64, sample: bool) -> bool {
    sample == (millis > 0)
}

pub open spec fn wake_deadline_rule<T>(shorten: bool, previous: T, sample: T, next: T) -> bool {
    if shorten { next == sample } else { next == previous }
}

pub open spec fn pending_start_rule<T>(previous: Option<T>, sample: T, next: T) -> bool {
    match previous {
        None => next == sample,
        Some(first) => next == first,
    }
}

#[verifier::prophetic]
pub open spec fn permit_selection_rule<T, F: FnOnce() -> Option<T>>(
    startup: Option<T>, shared: F, selected: WorkAdmission<T>,
) -> bool {
    match selected {
        WorkAdmission::Acquired(permit) => startup == Some(permit)
            || (startup is None && shared.ensures((), Some(permit))),
        WorkAdmission::Defer(delay_ms) => startup is None && shared.ensures((), None)
            && delay_ms == 250,
    }
}

pub open spec fn work_completion_rule<T>(
    completed: bool, pending: Option<T>, count: u64, next: (Option<T>, Option<u64>),
) -> bool {
    if completed {
        next.0 is None && match next.1 {
            None => count == u64::MAX,
            Some(value) => value as int == count as int + 1,
        }
    } else {
        next == (pending, Some(count))
    }
}

pub open spec fn work_millis_rule(millis: u128, narrowed: u64) -> bool {
    narrowed as int == millis as int % (u64::MAX as int + 1)
}

pub open spec fn work_cancellation_rule(finished: bool, reason: Option<&str>) -> bool {
    match reason {
        None => finished,
        Some(label) => !finished && label@ == "cancelled"@,
    }
}
}
