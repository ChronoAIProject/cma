//! Scheduling transitions for work holding a background permit.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("background_work_decision_spec.rs");

// Rule — Work is due when no time remains, including at the deadline itself.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures background_due_rule(wait_ns, due)))]
pub fn background_due(wait_ns: u128) -> bool {
    wait_ns == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TimedOutcome<T, E> {
    Finished(Result<T, E>),
    TimedOut,
}

// Rule — Preserve a completed operation's exact result and distinguish a driver's timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures timed_outcome_rule(result, outcome)))]
pub fn timed_outcome<T, E, Timeout>(result: Result<Result<T, E>, Timeout>) -> TimedOutcome<T, E> {
    match result {
        Ok(result) => TimedOutcome::Finished(result),
        Err(_) => TimedOutcome::TimedOut,
    }
}

// Rule — Sample jitter randomness only for a nonzero requested delay.
#[cfg_attr(verus_keep_ghost, verus_spec(sample => ensures jitter_sample_rule(millis, sample)))]
pub fn jitter_sample_needed(millis: u64) -> bool {
    millis != 0
}

// Rule — On an accepted wake, replace the deadline only if the sample is strictly earlier.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures wake_deadline_rule(shorten, previous, sample, next)))]
pub fn wake_deadline<T: Copy>(shorten: bool, previous: T, sample: T) -> T {
    if shorten { sample } else { previous }
}

// Rule — A deferred or yielded sweep preserves its first pending sample.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures pending_start_rule(previous, sample, next)))]
pub fn pending_start<T: Copy>(previous: Option<T>, sample: T) -> T {
    previous.unwrap_or(sample)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkAdmission<T> {
    Acquired(T),
    Defer(u64),
}

// Rule — Use a startup permit, or consult the shared budget once and defer 250 ms on refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    requires startup is None ==> shared.requires(()),
    ensures permit_selection_rule(startup, shared, selected),
))]
pub fn select_work_permit<T, F: FnOnce() -> Option<T>>(
    startup: Option<T>,
    shared: F,
) -> WorkAdmission<T> {
    match startup {
        Some(permit) => WorkAdmission::Acquired(permit),
        None => match shared() {
            Some(permit) => WorkAdmission::Acquired(permit),
            None => WorkAdmission::Defer(250),
        },
    }
}

// Rule — Clear pending state and increment the counter only on a completed sweep.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures work_completion_rule(completed, pending, count, next),
))]
pub fn work_completion<T: Copy>(
    completed: bool,
    pending: Option<T>,
    count: u64,
) -> (Option<T>, Option<u64>) {
    if completed {
        (None, count.checked_add(1))
    } else {
        (pending, Some(count))
    }
}

// Rule — Retain the low 64 bits of a sampled millisecond count.
#[cfg_attr(verus_keep_ghost, verus_spec(narrowed => ensures work_millis_rule(millis, narrowed)))]
pub fn work_millis(millis: u128) -> u64 {
    const MODULUS: u128 = u64::MAX as u128 + 1;
    (millis % MODULUS) as u64
}

// Rule — Only an unfinished attempt records a cancellation when it is dropped.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures work_cancellation_rule(finished, reason)))]
pub fn work_cancellation(finished: bool) -> Option<&'static str> {
    if finished { None } else { Some("cancelled") }
}
