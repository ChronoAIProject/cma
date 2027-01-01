//! Decisions for observing and publishing native Runtime context.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_context_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ADOPTION_REFRESH_ATTEMPTS: usize = 3;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const ADOPTION_SLOW_REFRESH_NANOS: u128 = 30_000_000_000;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_context_state_rule(deleting, mode, ready, result)))]
pub fn native_context_state(deleting: bool, mode: Option<&str>, ready: bool) -> &'static str {
    if deleting {
        "terminating"
    } else if matches!(mode, Some(mode) if mode == "Suspended") {
        "suspended"
    } else if ready {
        "running"
    } else {
        "pending"
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_context_refresh_rule(attempt, elapsed_nanos, result)))]
pub fn native_context_refresh_delay(attempt: usize, elapsed_nanos: u128) -> Option<u64> {
    if attempt >= ADOPTION_REFRESH_ATTEMPTS - 1 {
        None
    } else if elapsed_nanos < ADOPTION_SLOW_REFRESH_NANOS {
        Some(250)
    } else {
        Some(500)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_context_hydration_rule(graph_matches, running, container, restart_count, result)))]
pub fn native_context_hydration_matches(
    graph_matches: bool,
    running: bool,
    container: Option<&str>,
    restart_count: Option<i32>,
) -> bool {
    graph_matches && running
        && matches!(container, Some(container) if !container.is_empty())
        && matches!(restart_count, Some(count) if count >= 0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeContextPublication {
    Reuse,
    Changed,
    Publish,
    EvictAndPublish,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_context_publication_rule(current, unchanged, count, limit, result)))]
pub fn native_context_publication(
    current: Option<(bool, bool)>,
    unchanged: bool,
    count: usize,
    limit: usize,
) -> NativeContextPublication {
    if matches!(current, Some((true, true))) {
        NativeContextPublication::Reuse
    } else if !unchanged {
        NativeContextPublication::Changed
    } else if current.is_none() && count >= limit {
        NativeContextPublication::EvictAndPublish
    } else {
        NativeContextPublication::Publish
    }
}
