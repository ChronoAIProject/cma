use layer2_core::sandbox::channel_usage::{
    bounded_cursor_prefix, channel_history_cursor, channel_history_window, decimal_cursor_prefix,
};
use vstd::prelude::*;

verus! {

pub fn check_channel_history_window(revision: u64, cursor: u64, limit: u32) {
    let result = channel_history_window(revision, cursor, limit);
    let first = channel_history_window(3, 0, 1);
    let last = channel_history_window(3, 1, 2);
    let empty = channel_history_window(3, 3, 1);
    let beyond = channel_history_window(3, 4, 1);
    let zero = channel_history_window(3, 0, 0);
    assert((result is Some) == (cursor <= revision && limit > 0)
        && (result is Some ==> result->Some_0.limit == limit
            && (result->Some_0.predecessor is None) == (cursor == 0))
        && first is Some && first->Some_0.expected == 2
        && first->Some_0.cursor_row == Some(0u32) && first->Some_0.predecessor is None
        && last is Some && last->Some_0.expected == 2
        && last->Some_0.cursor_row is None && last->Some_0.predecessor == Some(1u64)
        && empty is Some && empty->Some_0.expected == 0 && empty->Some_0.cursor_row is None
        && beyond is None && zero is None); // checks channel_history_window_rule with check_channel_history_window in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_history_checks_hidden_lookahead_gaps_and_latest_summary
}

pub fn check_channel_history_cursor(limit: u16, cursor: Option<&[u8]>) {
    let result = channel_history_cursor(limit, 200, cursor);
    let absent = channel_history_cursor(200, 200, None);
    let over_limit = channel_history_cursor(201, 200, None);
    let zero_limit = channel_history_cursor(0, 200, None);
    let digits: &[u8] = &[b'4', b'2'];
    let padded: &[u8] = &[b'0', b'2'];
    proof {
        assert(digits@ =~= seq![52u8, 50u8]);
        assert(padded@ =~= seq![48u8, 50u8]);
        reveal_with_fuel(decimal_cursor_prefix, 3);
        assert(decimal_cursor_prefix(digits@, 0) == Some(0));
        assert(decimal_cursor_prefix(digits@, 1) == Some(4));
        assert(decimal_cursor_prefix(digits@, 2) == Some(42));
        assert forall |width: nat| width <= digits@.len() implies bounded_cursor_prefix(digits@, width) by {
            assert(width == 0 || width == 1 || width == 2);
        };
    }
    let revision = channel_history_cursor(1, 200, Some(digits));
    let padded_result = channel_history_cursor(1, 200, Some(padded));
    assert(
        (limit == 0 || limit > 200 ==> result is None)
        && (1 <= limit <= 200 && cursor is None ==> result == Some(0u64))
        && (cursor is Some && result is Some ==> 0 < result->Some_0 <= i64::MAX)
        && absent == Some(0u64) && over_limit is None && zero_limit is None
        && revision == Some(42u64) && padded_result is None
    ); // checks channel_history_cursor_rule with check_channel_history_cursor in channel_usage_records::channel_usage_history_page_pins_predecessor_and_lookahead
}

}
