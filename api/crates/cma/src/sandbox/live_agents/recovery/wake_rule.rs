#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("wake_rule_spec.rs");

include!("wake_completion.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConnectionRetryWake {
    None,
    Request(bool),
    Arm(u64),
}

/// A hold that expires during the demand read needs a wake now. A future
/// hold needs a timer only if the Agent lacks a still-future timer at or before that deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(wake =>
    ensures connection_retry_wake_rule(waiting, observed_at, checked_at, until, armed, wake)
))]
pub fn connection_retry_wake(
    waiting: bool,
    observed_at: u64,
    checked_at: u64,
    until: u64,
    armed: Option<u64>,
) -> ConnectionRetryWake {
    if !waiting || observed_at >= until {
        return ConnectionRetryWake::None;
    }
    if checked_at >= until {
        return ConnectionRetryWake::Request(armed == Some(until));
    }
    match armed {
        Some(existing) if checked_at < existing && existing <= until => ConnectionRetryWake::None,
        _ => ConnectionRetryWake::Arm(until),
    }
}

/// A timer that no longer owns the pending slot has no effect. An exact
/// timer consumes its slot, and wakes reconciliation only for live demand.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures elapsed_connection_retry_rule(same_timer, waiting, action)
))]
pub fn elapsed_connection_retry(same_timer: bool, waiting: bool) -> Option<bool> {
    if same_timer {
        Some(waiting)
    } else {
        None
    }
}
