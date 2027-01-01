use cma_core_store::agent_log_segments::reads::scan::rules::{
    leaf_offset, next_position, scan_complete,
};
use vstd::prelude::*;

verus! {

fn leaf_offset_retains_the_signed_distance() {
    let last = leaf_offset(7, 5);
    let earlier = leaf_offset(4, 5);
    let overflow = leaf_offset(i64::MAX, -1);
    assert(last == Some(2i64) && earlier == Some((-1i64) as i64) && overflow == None); // checks segment_leaf_offset_rule with leaf_offset_retains_the_signed_distance in agent_log_segment_scan::scan_and_tail_require_the_original_leaf_and_position
}

fn cursor_advances_to_the_adjacent_position() {
    let next = next_position(7);
    let last = next_position(i64::MAX - 1);
    let overflow = next_position(i64::MAX);
    assert(next == Some(8) && last == Some(i64::MAX) && overflow == None); // checks segment_next_position_rule with cursor_advances_to_the_adjacent_position in agent_log_segment_scan::scan_visits_in_order_and_completes_after_the_terminal_read
}

fn only_the_position_after_the_end_completes_the_scan() {
    let complete = scan_complete(8, 7);
    let short = scan_complete(7, 7);
    let extra = scan_complete(9, 7);
    let overflow = scan_complete(i64::MIN, i64::MAX);
    assert(complete && !short && !extra && !overflow); // checks segment_scan_complete_rule with only_the_position_after_the_end_completes_the_scan in agent_log_segment_scan::scan_visits_in_order_and_completes_after_the_terminal_read
}

}
