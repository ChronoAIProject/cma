#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum ConnectionEnd {
    Recorder,
    ReconnectRequest,
}

#[cfg(verus_keep_ghost)]
include!("selection_spec.rs");

/// Exact writer loss allows verified reattachment at the current authority.
/// A target-only request fences the authority and a different writer is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures reconnect_source_is(channel_matches, result),
))]
pub(super) fn reconnect_source(channel_matches: Option<bool>) -> Option<ConnectionEnd> {
    match channel_matches {
        Some(true) => Some(ConnectionEnd::Recorder),
        Some(false) => None,
        None => Some(ConnectionEnd::ReconnectRequest),
    }
}
