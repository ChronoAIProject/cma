//! Classify the session ID on a scoped retained-output frame.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_output_identity_spec.rs");

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionIdCheck<'a> {
    Missing,
    NonString,
    String(&'a str),
}

// Rule — Accept only a string ID equal to the active session and label the exact refusal otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_id_refusal_rule(id, session, result)))]
pub fn session_id_refusal(id: SessionIdCheck<'_>, session: &str) -> Option<&'static str> {
    match id {
        SessionIdCheck::Missing => Some("missing"),
        SessionIdCheck::NonString => Some("not_string"),
        SessionIdCheck::String(id) => {
            if id == session {
                None
            } else {
                Some("different")
            }
        }
    }
}

/// Check the stream and the next retained output position before delivery.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_output_position_rule(
    stream, expected_stream, cursor, previous, allowed
)))]
pub fn retained_output_position_allowed(
    stream: u128,
    expected_stream: u128,
    cursor: u64,
    previous: Option<u64>,
) -> bool {
    if stream != expected_stream || cursor == 0 {
        return false;
    }
    match previous {
        None => true,
        Some(previous) => previous.checked_add(1) == Some(cursor),
    }
}

/// Choose a newer cursor after the acknowledgement has been written.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures acknowledged_output_progress_rule(current, receipt, next)))]
pub fn acknowledged_output_progress(current: u64, receipt: u64) -> Option<u64> {
    if receipt > current {
        Some(receipt)
    } else {
        None
    }
}
