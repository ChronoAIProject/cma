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

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

/// An absent cursor starts at zero. A supplied revision is positive canonical decimal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_history_cursor_rule(limit, max_limit, cursor, result)))]
pub fn channel_history_cursor(limit: u16, max_limit: u16, cursor: Option<&[u8]>) -> Option<u64> {
    if limit == 0 || limit > max_limit {
        return None;
    }
    let Some(bytes) = cursor else {
        return Some(0);
    };
    if bytes.is_empty() || bytes[0] < b'1' || bytes[0] > b'9' {
        return None;
    }

    let mut end = 0;
    let mut value = 0_u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 < limit <= max_limit, cursor == Some(bytes),
            end <= bytes.len(), bytes@.len() > 0, b'1' <= bytes@[0] <= b'9',
            value <= i64::MAX, end == 0 || value > 0,
            decimal_cursor_prefix(bytes@, end as nat) == Some(value as int),
            forall |width: nat| width <= end ==> bounded_cursor_prefix(bytes@, width),
        decreases bytes.len() - end
    ))]
    while end < bytes.len() {
        let digit = bytes[end];
        proof! { reveal_with_fuel(decimal_cursor_prefix, 2); }
        if !digit.is_ascii_digit() {
            proof! {
                assert(decimal_cursor_prefix(bytes@, (end + 1) as nat) is None);
                assert(!bounded_cursor_prefix(bytes@, (end + 1) as nat));
                assert(!(forall |width: nat| width <= bytes@.len() ==> bounded_cursor_prefix(bytes@, width))) by {
                    if forall |width: nat| width <= bytes@.len() ==> bounded_cursor_prefix(bytes@, width) {
                        assert(bounded_cursor_prefix(bytes@, (end + 1) as nat));
                    }
                };
            }
            return None;
        }
        let next = u128::from(value) * 10 + u128::from(digit - b'0');
        if next > i64::MAX as u128 {
            proof! {
                assert(decimal_cursor_prefix(bytes@, (end + 1) as nat) == Some(next as int));
                assert(!bounded_cursor_prefix(bytes@, (end + 1) as nat));
                assert(!(forall |width: nat| width <= bytes@.len() ==> bounded_cursor_prefix(bytes@, width))) by {
                    if forall |width: nat| width <= bytes@.len() ==> bounded_cursor_prefix(bytes@, width) {
                        assert(bounded_cursor_prefix(bytes@, (end + 1) as nat));
                    }
                };
            }
            return None;
        }
        value = next as u64;
        end += 1;
        proof! {
            assert(decimal_cursor_prefix(bytes@, end as nat) == Some(value as int));
            assert(bounded_cursor_prefix(bytes@, end as nat));
        }
    }
    Some(value)
}
