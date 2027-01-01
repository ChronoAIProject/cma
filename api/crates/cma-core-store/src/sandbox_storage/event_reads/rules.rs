//! Which stored sequences make a whole event history or a whole page.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — The next event of a history has exactly the next sequence and does not pass the recorded head.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures event_history_step_rule(sequence, event, last_seq, next)))]
pub fn event_history_step(sequence: u64, event: u64, last_seq: u64) -> Option<u64> {
    match sequence.checked_add(1) {
        Some(next) if next == event && event <= last_seq => Some(next),
        _ => None,
    }
}

/// Rule — A sequence reaches the recorded head only when both are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(reached => ensures event_head_reached_rule(sequence, head, reached)))]
pub fn event_head_reached(sequence: u64, head: u64) -> bool {
    sequence == head
}

/// Rule — A page asks for at least one row and at most the largest page.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures event_page_limit_rule(limit, largest, valid)))]
pub fn event_page_limit(limit: u16, largest: u16) -> bool {
    limit != 0 && limit <= largest
}

/// Rule — A page holds the rows between its cursor and the head, up to its limit.
#[cfg_attr(verus_keep_ghost, verus_spec(length => ensures event_page_length_rule(after, last_seq, limit, length)))]
pub fn event_page_length(after: u64, last_seq: u64, limit: u16) -> u64 {
    if after >= last_seq {
        return 0;
    }
    let available = last_seq - after;
    if available < limit as u64 {
        available
    } else {
        limit as u64
    }
}

/// Rule — A page row has the sequence of its place after the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(placed => ensures event_page_row_rule(after, offset, sequence, placed)))]
pub fn event_page_row(after: u64, offset: u64, sequence: u64) -> bool {
    match after.checked_add(offset) {
        Some(before) => before < sequence && sequence - before == 1,
        None => false,
    }
}
