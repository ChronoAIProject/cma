//! Explain the actual loss of a receiver's placement.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_placement_rules_spec.rs");

// Rule — Distinguish absent placement, foreign assignment and ended custody with a current assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures placement_loss_reason_rule(current, reason)))]
pub fn placement_loss_reason(current: Option<bool>) -> &'static str {
    match current {
        None => "placement expired or withdrawn",
        Some(false) => "shard left the lease member",
        Some(true) => "placement deadline passed or its watch closed",
    }
}
