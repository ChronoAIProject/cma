use cma_conversation_domain::capture_window::{captured_row_matches, permits_capture_window, permits_captured_batch, permits_captured_turn};
use vstd::prelude::*;

verus! {

pub fn check_capture_window(from_revision: u64, to_revision: u64, from: u64, to: u64, cap: u64) {
    let actual = permits_capture_window(from_revision, to_revision, from, to, cap);
    let limit = permits_capture_window(1, 65, 8, 11, 3);
    let too_many_revisions = permits_capture_window(1, 66, 8, 11, 3);
    let too_many_rows = permits_capture_window(1, 65, 8, 12, 3);
    let no_rows = permits_capture_window(1, 2, 8, 8, 3);
    let ghost bounded = actual ==> 1 <= to_revision as int - from_revision as int <= 64
        && 1 <= to as int - from as int <= cap;
    assert(bounded && limit && !too_many_revisions && !too_many_rows && !no_rows); // checks capture_window_rule with capture_window_client::check_capture_window in capture_window::capture_bounds_are_inclusive_and_strictly_advance
}

pub fn check_captured_turn(turn: u64, head: u64, active: Option<u64>) {
    let allowed = permits_captured_turn(turn, head, active);
    let exact = permits_captured_turn(4, 8, Some(4));
    let future = permits_captured_turn(5, 8, Some(4));
    let absent = permits_captured_turn(8, 8, None);
    let zero = permits_captured_turn(0, 8, None);
    let ghost advances_existing_turn = allowed ==> 0 < turn <= head
        && (active matches Some(sequence) ==> turn <= sequence);
    assert(advances_existing_turn && exact && !future && absent && !zero); // checks captured_turn_rule with capture_window_client::check_captured_turn in capture_window::capture_bounds_are_inclusive_and_strictly_advance
}

pub fn check_captured_batch(
    before_revision: u64, after_revision: u64, from: u64, to: u64, count: u64, limit: u64,
) {
    let actual = permits_captured_batch(before_revision, after_revision, from, to, count, limit);
    let no_rows = permits_captured_batch(5, 6, 7, 7, 0, 2048);
    let exact_max = permits_captured_batch(5, 69, 7, 2055, 2048, 2048);
    let missing = permits_captured_batch(5, 6, 7, 9, 1, 2048);
    let overflow = permits_captured_batch(5, 6, u64::MAX, 0, 1, 2048);
    assert(actual ==> from as int + count as int == to && count <= limit);
    assert(no_rows && exact_max && !missing && !overflow); // checks captured_batch_rule with capture_window_client::check_captured_batch in capture_window::captured_batches_require_every_original_row
}

pub fn check_captured_row(agent: &str, row_agent: &str, from: u64, offset: u64, seq: u64) {
    let actual = captured_row_matches(agent, row_agent, from, offset, seq, "stamp");
    let first = captured_row_matches("agent", "agent", 8, 0, 9, "stamp");
    let predecessor = captured_row_matches("agent", "agent", 8, 0, 8, "stamp");
    let stamped = captured_row_matches("agent", "agent", 8, 0, 9, "");
    let foreign = captured_row_matches("agent", "Agent", 8, 0, 9, "stamp");
    proof {
        reveal_strlit("stamp");
        reveal_strlit("");
        reveal_strlit("agent");
        reveal_strlit("Agent");
    }
    assert(actual ==> row_agent@ == agent@ && seq == from as int + offset as int + 1);
    assert(first && !predecessor && !stamped && !foreign); // checks captured_row_rule with capture_window_client::check_captured_row in capture_window::captured_batches_require_every_original_row
}

}
