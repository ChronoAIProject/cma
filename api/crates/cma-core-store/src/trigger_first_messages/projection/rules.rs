//! Decide whether the end of a command also closes its first message.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only a first message whose command has ended without a dispatch is closed here. After a dispatch the turn itself reports the end.
#[cfg_attr(verus_keep_ghost, verus_spec(closes => ensures undispatched_message_rule(has_ended, was_dispatched, is_first, closes)))]
pub fn closes_message(has_ended: bool, was_dispatched: bool, is_first: bool) -> bool {
    has_ended && !was_dispatched && is_first
}
