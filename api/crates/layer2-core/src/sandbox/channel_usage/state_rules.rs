//! Retained Channel usage state and timestamp decisions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("state_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ACTIVE_CHANNEL_BINDINGS: usize = 16;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_state_header_rule(schema, revision, active, first_use, changed, result)))]
pub fn channel_state_header(
    schema: u16,
    revision: u64,
    active: usize,
    first_use: bool,
    changed: bool,
) -> bool {
    schema == 1
        && revision <= i64::MAX as u64
        && active <= MAX_ACTIVE_CHANNEL_BINDINGS
        && if revision == 0 {
            !changed && active == 0 && !first_use
        } else {
            changed
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_state_flags_rule(revision, active, result)))]
pub fn channel_state_flags(revision: u64, active: usize) -> (bool, bool) {
    (active != 0, revision != 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_timestamp_order_rule(first, last, result)))]
pub fn channel_timestamp_order(first: Option<u64>, last: Option<u64>) -> bool {
    match (first, last) {
        (Some(first), Some(last)) => first <= last,
        _ => false,
    }
}

/// An absent usage pair is valid. Present values must decode and fit the closed window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_usage_window_order_rule(first, last, start, end, result)))]
pub fn channel_usage_window_order(
    first: Option<Option<u64>>,
    last: Option<Option<u64>>,
    start: Option<u64>,
    end: Option<u64>,
) -> bool {
    match (first, last) {
        (None, None) => true,
        (Some(first), Some(last)) => {
            channel_timestamp_order(start, first)
                && channel_timestamp_order(first, last)
                && channel_timestamp_order(last, end)
        }
        _ => false,
    }
}
