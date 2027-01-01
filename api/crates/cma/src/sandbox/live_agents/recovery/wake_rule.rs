#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("wake_rule_spec.rs");

/// Choose the persisted end of a live hold only for a waiting message and
/// only when the Agent has no wake that will run at or before it.
#[cfg_attr(verus_keep_ghost, verus_spec(wake =>
    ensures connection_retry_wake_rule(waiting, now, until, armed, wake)
))]
pub fn connection_retry_wake(
    waiting: bool,
    now: u64,
    until: u64,
    armed: Option<u64>,
) -> Option<u64> {
    if !waiting || now >= until {
        return None;
    }
    match armed {
        Some(existing) if existing <= until => None,
        _ => Some(until),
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
