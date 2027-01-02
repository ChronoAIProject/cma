//! Decide which publication the binding of a reused Agent may name.
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — The reuse of an Agent wrote at most one log entry.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures reuse_entry_count_rule(before, last, fits)))]
pub fn reuse_entries_fit(before: i64, last: i64) -> bool {
    last as i128 - before as i128 <= 1
}

/// The state of a first message that a log entry reports.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageChange {
    pub state: FirstMessageDelivery,
    pub recovery: u32,
}

// Rule — The only log entry of a reuse is the queued first message before any recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(queued => ensures reuse_entry_rule(entry, queued)))]
pub fn entry_queues_message(entry: Option<MessageChange>) -> bool {
    match entry {
        Some(entry) => matches!(entry.state, FirstMessageDelivery::Queued) && entry.recovery == 0,
        None => false,
    }
}
