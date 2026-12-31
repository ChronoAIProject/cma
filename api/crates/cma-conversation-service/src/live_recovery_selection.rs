#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionEnd {
    Recorder,
    ReconnectRequest,
}

#[cfg(verus_keep_ghost)]
include!("live_recovery_selection_spec.rs");

/// Exact writer loss allows verified reattachment at the current authority.
/// A target-only request fences the authority and a different writer is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures reconnect_source_is(channel_matches, result),
))]
pub fn reconnect_source(channel_matches: Option<bool>) -> Option<ConnectionEnd> {
    match channel_matches {
        Some(true) => Some(ConnectionEnd::Recorder),
        Some(false) => None,
        None => Some(ConnectionEnd::ReconnectRequest),
    }
}

// Rule — Reconnect only the retained writer's exact conversation and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures reconnect_target_matches_rule(expected, retained, result),
))]
pub fn reconnect_target_matches(expected: (&str, u64), retained: (&str, u64)) -> bool {
    expected.0 == retained.0 && expected.1 == retained.1
}
