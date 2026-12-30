use layer2_core::sandbox::channel_usage::channel_history_window;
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

}
