//! Select the predecessor, visible boundary and lookahead for a retained history page.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("history_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChannelHistoryWindow {
    pub predecessor: Option<u64>,
    pub expected: u64,
    pub limit: u32,
    pub cursor_row: Option<u32>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_history_window_rule(revision, cursor, limit, result)))]
pub fn channel_history_window(
    revision: u64,
    cursor: u64,
    limit: u32,
) -> Option<ChannelHistoryWindow> {
    if cursor > revision || limit == 0 {
        return None;
    }
    let remaining = revision - cursor;
    let predecessor = if cursor == 0 { None } else { Some(cursor) };
    let (expected, cursor_row) = if remaining > u64::from(limit) {
        (u64::from(limit) + 1, Some(limit - 1))
    } else {
        (remaining, None)
    };
    Some(ChannelHistoryWindow {
        predecessor,
        expected,
        limit,
        cursor_row,
    })
}
