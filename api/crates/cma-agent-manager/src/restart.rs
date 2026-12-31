//! Restart timing for supervised Agent Manager workers.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RESTART_WINDOW_SECONDS: u64 = 60;

// Rule — Record either expired deadline on an active worker. Only the scheduling deadline can trigger a restart.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures worker_stall_rule(status, wake_expired, discovery_expired, plan)))]
pub fn worker_stall_plan(
    status: &'static str,
    wake_expired: bool,
    discovery_expired: bool,
) -> (Option<&'static str>, bool) {
    let next =
        if (status == "running" || status == "starting") && (wake_expired || discovery_expired) {
            Some("suspected_stall")
        } else {
            None
        };
    (
        next,
        wake_expired && (next.is_some() || status == "suspected_stall"),
    )
}

// Rule — The rolling failure window excludes observations aged sixty seconds or more.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures failure_window_rule(age_ns, retained)))]
pub fn failure_within_restart_window(age_ns: u128) -> bool {
    age_ns < RESTART_WINDOW_SECONDS as u128 * 1_000_000_000
}

// Rule — Start backoff at one second when no previous failure remains in the window.
#[cfg_attr(verus_keep_ghost, verus_spec(backoff => ensures reset_backoff_rule(remaining_failures, previous, backoff)))]
pub fn restart_backoff(remaining_failures: usize, previous: u64) -> u64 {
    if remaining_failures == 0 {
        1
    } else {
        previous
    }
}

// Rule — At the fifth failure in the window, wait for a whole window instead of the current backoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_delay_rule(failures, backoff, result)))]
pub fn restart_delay(failures: usize, backoff: u64) -> (&'static str, u64) {
    if failures >= 5 {
        ("restart_limited", RESTART_WINDOW_SECONDS)
    } else {
        ("backoff", backoff)
    }
}

// Rule — Double the restart backoff with a ceiling of sixteen seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_backoff_rule(backoff, result)))]
pub fn next_backoff(backoff: u64) -> u64 {
    if backoff >= 8 {
        16
    } else {
        backoff * 2
    }
}
