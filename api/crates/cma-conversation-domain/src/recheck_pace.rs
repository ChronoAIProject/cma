//! How soon a worker looks again at a command that it could not start.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recheck_pace_spec.rs");

// Rule — A waiting message is rechecked every second in its first 30 seconds and every 5 seconds until it is 2 minutes old. Later, or with an unknown or future admission, the normal pace applies.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds =>
    ensures message_recheck_rule(now, admitted, waiting, seconds),
))]
pub fn message_recheck_seconds(
    now: Option<u64>,
    admitted: Option<u64>,
    waiting: bool,
) -> Option<u64> {
    match (now, admitted) {
        (Some(now), Some(admitted)) if waiting && admitted <= now => {
            let age = now - admitted;
            if age < 30 {
                Some(1)
            } else if age < 120 {
                Some(5)
            } else {
                None
            }
        }
        _ => None,
    }
}

// Rule — A command still waits only while the known time is before its known queue deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(waiting =>
    ensures queue_deadline_rule(now, deadline, waiting),
))]
pub fn before_queue_deadline(now: Option<u64>, deadline: Option<u64>) -> bool {
    match (now, deadline) {
        (Some(now), Some(deadline)) => now < deadline,
        _ => false,
    }
}

// Rule — A cooldown never passes the queue deadline. An interrupt that would wait until the deadline is retried sooner.
#[cfg_attr(verus_keep_ghost, verus_spec(cooldown =>
    ensures recheck_cooldown_rule(interrupt, delay, remaining, retry, cooldown),
))]
pub fn recheck_cooldown(interrupt: bool, delay: u128, remaining: u128, retry: u128) -> u128 {
    if delay < remaining {
        delay
    } else if interrupt && retry < remaining {
        retry
    } else {
        remaining
    }
}
