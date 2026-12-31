//! Bounds of one replayed part of an Agent's event history.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("replay_bounds_spec.rs");

/// The most rows in one replay request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_REPLAY_ROWS: u16 = 200;
/// The most serialized bytes in one replay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_REPLAY_BYTES: usize = 4 * 1024 * 1024;

// Rule — A replay request asks for 1 to 200 rows.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures replay_limit_rule(limit, valid),
))]
pub fn valid_replay_limit(limit: u16) -> bool {
    limit != 0 && limit <= MAX_REPLAY_ROWS
}

// Rule — A replay starts no later than its end, ends no later than the captured head, and reads the rows in between up to its limit.
#[cfg_attr(verus_keep_ghost, verus_spec(count =>
    ensures replay_count_rule(after, through, head, limit, count),
))]
pub fn replay_row_count(after: u64, through: u64, head: u64, limit: u16) -> Option<u16> {
    if after > through || through > head {
        return None;
    }
    let rows = through - after;
    Some(if rows < limit as u64 {
        rows as u16
    } else {
        limit
    })
}

// Rule — A replay of the latest rows starts its limit before the end, or at the start of the history.
#[cfg_attr(verus_keep_ghost, verus_spec(after =>
    ensures replay_suffix_rule(through, limit, after),
))]
pub fn replay_suffix_start(through: u64, limit: u16) -> u64 {
    through.saturating_sub(limit as u64)
}

// Rule — A replay is complete when it saw every expected row and, after the start of the history, the row before them.
#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    ensures replay_complete_rule(after, count, seen, complete),
))]
pub fn replay_is_complete(after: u64, count: u16, seen: u64) -> bool {
    let predecessor = if after > 0 { 1 } else { 0 };
    seen == count as u64 + predecessor
}

// Rule — A row fits while the replay stays within its byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(fits =>
    ensures replay_bytes_rule(used, size, fits),
))]
pub fn replay_row_fits(used: usize, size: usize) -> bool {
    size <= MAX_REPLAY_BYTES && used <= MAX_REPLAY_BYTES - size
}

// Rule — A log page continues after its last row when it stopped before the head or is full. An empty page has no continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures log_page_next_rule(last, returned, through, limit, next),
))]
pub fn log_page_next(last: Option<u64>, returned: usize, through: u64, limit: u16) -> Option<u64> {
    match last {
        Some(sequence) if sequence < through || returned == limit as usize => Some(sequence),
        _ => None,
    }
}

// Rule — The start of the active turn is read from the row before it, and that turn lies inside the captured history.
#[cfg_attr(verus_keep_ghost, verus_spec(after =>
    ensures replay_turn_start_rule(turn, head, after),
))]
pub fn replay_turn_start(turn: u64, head: u64) -> Option<u64> {
    if turn == 0 || turn > head {
        None
    } else {
        Some(turn - 1)
    }
}
