//! Scheduling rules for shared background work.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("background_decision_spec.rs");

// Rule — While foreground work is active, admit shared background work only when all shared permits are idle.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires reserved <= capacity,
    ensures shared_enter_rule(capacity, reserved, foreground, available, allowed),
))]
pub fn shared_enter_allowed(
    capacity: usize,
    reserved: usize,
    foreground: usize,
    available: usize,
) -> bool {
    let shared = capacity - reserved;
    foreground == 0 || available >= shared
}

// Rule — An idle wake must preserve an active sweep, failed backoff, or budget deferral.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures idle_wake_rule(active, failures, pending, remaining_ns, plan),
))]
pub fn idle_wake_plan(active: bool, failures: u32, pending: bool, remaining_ns: u128) -> Option<bool> {
    if active || failures != 0 || pending {
        None
    } else {
        Some(remaining_ns > 0)
    }
}

// Rule — A worker starts only when it is inactive and its waiting period has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures attempt_start_rule(active, ready, allowed)))]
pub fn attempt_start_allowed(active: bool, ready: bool) -> bool {
    !active && ready
}

// Rule — Timeout wins; otherwise report an unavailable, completed, or resumable sweep.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures attempt_reason_rule(timed_out, complete, reason)))]
pub fn attempt_reason(timed_out: bool, complete: Option<bool>) -> &'static str {
    if timed_out {
        return "deadline";
    }
    match complete {
        None => "unavailable",
        Some(true) => "complete",
        Some(false) => "yielded",
    }
}

// Rule — Completion clears pending work; yielding resets failures; other outcomes back off to sixty seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures attempt_finish_rule(reason, failures, interval_ms, plan)))]
pub fn attempt_finish_plan(reason: &str, failures: u32, interval_ms: u64) -> (u32, bool, u64) {
    if reason == "complete" {
        return (0, true, interval_ms);
    }
    if reason == "yielded" {
        return (0, false, 250);
    }
    if failures >= 5 {
        return (6, false, 60_000);
    }
    let next = failures + 1;
    let seconds = 1_u64 << next;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(1 <= seconds <= 32) by (bit_vector)
            requires next <= 5, seconds == 1_u64 << next;
    }
    (next, false, 1000 * seconds)
}

// Rule — Equal jitter selects a millisecond between the rounded 75% floor and the full delay.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures jitter_rule(millis, random, delay)))]
pub fn jitter_millis(millis: u64, random: u64) -> u64 {
    let spread = millis / 4;
    let offset = random % (spread + 1);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(offset <= spread);
    }
    millis - spread + offset
}

// Rule — Background work requires at least one slot.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures background_capacity_rule(capacity, allowed)))]
pub fn background_capacity_valid(capacity: usize) -> bool {
    capacity != 0
}

// Rule — Acquiring a foreground guard adds exactly one, subject to the counter limit.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures acquire_foreground_rule(current, next)))]
pub fn acquire_foreground(current: usize) -> Option<usize> {
    current.checked_add(1)
}

// Rule — Releasing a foreground guard removes exactly one from a nonempty counter.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures release_foreground_rule(current, next)))]
pub fn release_foreground(current: usize) -> Option<usize> {
    current.checked_sub(1)
}
