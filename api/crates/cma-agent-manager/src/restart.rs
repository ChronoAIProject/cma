//! Restart timing for supervised Agent Manager workers.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RESTART_WINDOW_SECONDS: u64 = 60;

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
