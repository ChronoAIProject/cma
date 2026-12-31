use cma_conversation_domain::capture_replay::{
    keeps_output_head, keeps_transcript_prefix, matches_captured_head, replay_capture_step, CaptureEvent, CaptureReplay, CapturedHead,
};
use cma_conversation_domain::capture_window::{captured_row_matches, permits_capture_window, permits_captured_batch, permits_captured_turn};
use cma_conversation_domain::feedback_page::{feedback_page_more, valid_feedback_page_limit, valid_feedback_page_row};
use cma_conversation_domain::live_fragment_text::live_fragment_suffix;
use cma_conversation_domain::transcript_page::{
    transcript_page_end, transcript_page_includes_message, transcript_page_matches_head, transcript_page_successor, valid_transcript_page,
};
use cma_conversation_domain::transcript_rows::{
    inside_transcript_window, transcript_creation, transcript_matches_conversation, transcript_window_end, valid_open_window,
    valid_transcript_owner, valid_transcript_row, valid_transcript_turn, valid_window_owner, TranscriptCreation,
};
use vstd::utf8::{encode_utf8_valid_utf8, is_char_boundary_start_end_of_seq};

verus! {

pub fn check_capture_window(from_revision: u64, to_revision: u64, from: u64, to: u64, cap: u64) {
    let actual = permits_capture_window(from_revision, to_revision, from, to, cap);
    let limit = permits_capture_window(1, 65, 8, 11, 3);
    let revisions = permits_capture_window(1, 66, 8, 11, 3);
    let rows = permits_capture_window(1, 65, 8, 12, 3);
    let none = permits_capture_window(1, 2, 8, 8, 3);
    let ghost bounded = actual ==> 1 <= to_revision - from_revision <= 64 && 1 <= to - from <= cap;
    assert(bounded && limit && !revisions && !rows && !none); // checks capture_window_rule with check_capture_window in capture_window::capture_bounds_are_inclusive_and_strictly_advance
}

pub fn check_captured_turn() {
    let exact = permits_captured_turn(4, 8, Some(4));
    let future = permits_captured_turn(5, 8, Some(4));
    let idle = permits_captured_turn(8, 8, None);
    let zero = permits_captured_turn(0, 8, None);
    assert(exact && !future && idle && !zero); // checks captured_turn_rule with check_captured_turn in capture_window::capture_bounds_are_inclusive_and_strictly_advance
}

pub fn check_captured_batch() {
    let empty = permits_captured_batch(5, 6, 7, 7, 0, 2048);
    let full = permits_captured_batch(5, 69, 7, 2055, 2048, 2048);
    let missing = permits_captured_batch(5, 6, 7, 9, 1, 2048);
    let wrapped = permits_captured_batch(5, 6, u64::MAX, 0, 1, 2048);
    assert(empty && full && !missing && !wrapped); // checks captured_batch_rule with check_captured_batch in capture_window::captured_batches_require_every_original_row
}

pub fn check_captured_row() {
    let first = captured_row_matches("agent", "agent", 8, 0, 9, "stamp");
    let predecessor = captured_row_matches("agent", "agent", 8, 0, 8, "stamp");
    let undated = captured_row_matches("agent", "agent", 8, 0, 9, "");
    let foreign = captured_row_matches("agent", "Agent", 8, 0, 9, "stamp");
    proof {
        reveal_strlit("stamp");
        reveal_strlit("");
        reveal_strlit("agent");
        reveal_strlit("Agent");
        assert("agent"@[0] != "Agent"@[0]);
    }
    assert(first && !predecessor && !undated && !foreign); // checks captured_row_rule with check_captured_row in capture_window::captured_batches_require_every_original_row
}

pub fn check_output_head() {
    let before = CapturedHead { revision: 3, last_seq: 9, active_turn: Some(7) };
    let same = keeps_output_head(before, CapturedHead { revision: 4, last_seq: 9, active_turn: Some(7) }, true);
    let status = keeps_output_head(before, CapturedHead { revision: 4, last_seq: 9, active_turn: Some(7) }, false);
    let longer = keeps_output_head(before, CapturedHead { revision: 4, last_seq: 10, active_turn: Some(7) }, true);
    let ended = keeps_output_head(before, CapturedHead { revision: 4, last_seq: 9, active_turn: None }, true);
    assert(same && !status && !longer && !ended); // checks output_head_kept_rule with check_output_head in capture_replay::a_capture_keeps_its_head_or_its_prefix
}

pub fn check_transcript_prefix() {
    let before = CapturedHead { revision: 3, last_seq: 9, active_turn: Some(7) };
    let longer = keeps_transcript_prefix(before, CapturedHead { revision: 3, last_seq: 10, active_turn: None });
    let same = keeps_transcript_prefix(before, before);
    let older = keeps_transcript_prefix(before, CapturedHead { revision: 2, last_seq: 10, active_turn: None });
    assert(longer && !same && !older); // checks transcript_prefix_rule with check_transcript_prefix in capture_replay::a_capture_keeps_its_head_or_its_prefix
}

pub fn check_capture_step(turn: u64) {
    let idle = CaptureReplay { active_turn: None, pending_stop: false };
    let open = CaptureReplay { active_turn: Some(3), pending_stop: false };
    let stopping = CaptureReplay { active_turn: Some(3), pending_stop: true };
    let started = replay_capture_step(idle, true, turn, CaptureEvent::Start(turn));
    let blocked = replay_capture_step(idle, false, turn, CaptureEvent::Start(turn));
    let ended = replay_capture_step(open, false, 4, CaptureEvent::End(3));
    let other = replay_capture_step(open, true, 4, CaptureEvent::End(2));
    let late = replay_capture_step(stopping, true, 5, CaptureEvent::Text { empty: false });
    let closed = replay_capture_step(stopping, true, 5, CaptureEvent::Status { from_current: true, to_stopped: true, allowed: false });
    assert(started == Some(CaptureReplay { active_turn: Some(turn), pending_stop: false }) && blocked is None && ended == Some(idle) && other is None && late is None && closed == Some(open)); // checks capture_step_rule with check_capture_step in capture_replay::replayed_rows_keep_the_original_turn_and_stop
}

pub fn check_captured_head() {
    let stopping = CaptureReplay { active_turn: Some(3), pending_stop: true };
    let open = CaptureReplay { active_turn: Some(3), pending_stop: false };
    let stopped = matches_captured_head(stopping, false, true, Some(3));
    let running = matches_captured_head(stopping, true, false, Some(3));
    let same = matches_captured_head(open, true, false, Some(3));
    let ended = matches_captured_head(open, true, false, None);
    assert(stopped && !running && same && !ended); // checks captured_head_rule with check_captured_head in capture_replay::replayed_rows_keep_the_original_turn_and_stop
}

pub fn check_transcript_page_shape() {
    let first = valid_transcript_page(None, None, None, 32);
    let next = valid_transcript_page(Some(1), Some(0), Some(1), 1);
    let stalled = valid_transcript_page(Some(1), Some(1), Some(1), 1);
    let partial = valid_transcript_page(Some(1), None, Some(1), 1);
    let oversized = valid_transcript_page(None, None, None, 33);
    assert(first && next && !stalled && !partial && !oversized); // checks transcript_page_shape_rule with check_transcript_page_shape in transcript_page::transcript_pages_require_complete_increasing_bounds
}

pub fn check_transcript_page_head() {
    let first = transcript_page_matches_head(None, 9);
    let same = transcript_page_matches_head(Some(9), 9);
    let older = transcript_page_matches_head(Some(8), 9);
    assert(first && same && !older); // checks transcript_page_head_rule with check_transcript_page_head in transcript_page::a_page_stays_inside_its_snapshot_and_turn
}

pub fn check_transcript_page_end() {
    let limited = transcript_page_end(2, 2, 7, 2);
    let exhausted = transcript_page_end(2, 4, 7, 4);
    let last = transcript_page_end(2, 18446744073709551614, u64::MAX, 32);
    let early = transcript_page_end(2, 1, 7, 2);
    let late = transcript_page_end(2, 7, 7, 2);
    assert(limited == Some(4u64) && exhausted == Some(7u64) && last == Some(u64::MAX) && early is None && late is None); // checks transcript_page_end_rule with check_transcript_page_end in transcript_page::a_page_stays_inside_its_snapshot_and_turn
}

pub fn check_transcript_page_message() {
    let queued = transcript_page_includes_message(2, 2, 4, 2);
    let resumed = transcript_page_includes_message(2, 4, 6, 2);
    let future = transcript_page_includes_message(2, 2, 4, 5);
    let next = transcript_page_includes_message(2, 4, 6, 5);
    assert(queued && !resumed && !future && next); // checks transcript_page_message_rule with check_transcript_page_message in transcript_page::the_first_page_of_a_turn_keeps_its_queued_owner_message
}

pub fn check_transcript_page_successor() {
    let partial = transcript_page_successor(3, 4, 6, Some(7));
    let finished = transcript_page_successor(3, 6, 6, Some(7));
    let last = transcript_page_successor(3, 6, 6, None);
    assert(partial == Some((3u64, 4u64)) && finished == Some((7u64, 6u64)) && last is None); // checks transcript_page_successor_rule with check_transcript_page_successor in transcript_page::the_first_page_of_a_turn_keeps_its_queued_owner_message
}

pub fn check_transcript_row() {
    let next = valid_transcript_row(true, true, 4, 9, Some(9));
    let unbounded = valid_transcript_row(true, true, 4, 9, None);
    let repeated = valid_transcript_row(true, true, 9, 9, None);
    let beyond = valid_transcript_row(true, true, 4, 10, Some(9));
    let undated = valid_transcript_row(true, false, 4, 9, None);
    let foreign = valid_transcript_row(false, true, 4, 9, None);
    assert(next && unbounded && !repeated && !beyond && !undated && !foreign); // checks transcript_row_rule with check_transcript_row in transcript_rows::rows_are_ordered_dated_and_bounded
}

pub fn check_transcript_creation() {
    let first = transcript_creation(1, true, false);
    let again = transcript_creation(1, true, true);
    let late = transcript_creation(2, true, false);
    let foreign = transcript_creation(1, false, true);
    assert(first is Accept && again is Duplicate && late is Foreign && foreign is Foreign); // checks transcript_creation_rule with check_transcript_creation in transcript_rows::an_agent_is_created_once_by_its_first_row
}

pub fn check_transcript_turn() {
    let first = valid_transcript_turn(false, None, 3);
    let nested = valid_transcript_turn(true, None, 3);
    let repeated = valid_transcript_turn(false, Some(3), 3);
    let zero = valid_transcript_turn(false, None, 0);
    assert(first && !nested && !repeated && !zero); // checks transcript_turn_rule with check_transcript_turn in transcript_rows::turns_open_once_in_order_with_one_owner_message
}

pub fn check_transcript_owner() {
    let opening = valid_transcript_owner(false, false, false);
    let second = valid_transcript_owner(false, true, false);
    let late = valid_transcript_owner(false, false, true);
    let steering = valid_transcript_owner(true, true, true);
    assert(opening && !second && !late && steering); // checks transcript_owner_rule with check_transcript_owner in transcript_rows::turns_open_once_in_order_with_one_owner_message
}

pub fn check_transcript_conversation() {
    let none = transcript_matches_conversation(None, None, None);
    let same = transcript_matches_conversation(Some("a"), Some(2), Some(("a", 2)));
    let older = transcript_matches_conversation(Some("a"), Some(3), Some(("a", 2)));
    let other = transcript_matches_conversation(Some("b"), Some(2), Some(("a", 2)));
    let unlogged = transcript_matches_conversation(Some("a"), Some(2), None);
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@[0] != "b"@[0]);
    }
    assert(none && same && !older && !other && !unlogged); // checks transcript_conversation_rule with check_transcript_conversation in transcript_rows::a_transcript_ends_in_the_conversation_of_the_agent
}

pub fn check_window_owner() {
    let queued = valid_window_owner(7, 5, Some(5));
    let other = valid_window_owner(7, 5, Some(4));
    let direct = valid_window_owner(7, 8, None);
    let early = valid_window_owner(7, 5, None);
    assert(queued && !other && direct && !early); // checks window_owner_rule with check_window_owner in transcript_rows::a_window_holds_its_owner_and_ends_at_its_terminal_row
}

pub fn check_window_end() {
    let ended = transcript_window_end(7, 8, Some(12), 20);
    let open = transcript_window_end(7, 8, None, 20);
    let last = transcript_window_end(7, 8, None, u64::MAX);
    let early = transcript_window_end(7, 8, Some(8), 20);
    assert(ended == Some(12u64) && open == Some(21u64) && last == Some(u64::MAX) && early is None); // checks window_end_rule with check_window_end in transcript_rows::a_window_holds_its_owner_and_ends_at_its_terminal_row
}

pub fn check_window_row() {
    let inside = inside_transcript_window(7, 8, 9);
    let start = inside_transcript_window(7, 7, 9);
    let end = inside_transcript_window(7, 9, 9);
    assert(inside && !start && !end); // checks window_row_rule with check_window_row in transcript_rows::a_window_holds_its_owner_and_ends_at_its_terminal_row
}

pub fn check_window_active() {
    let active = valid_open_window(7, 20, 20, Some(7));
    let ended = valid_open_window(7, 20, 20, None);
    let earlier = valid_open_window(7, 19, 20, None);
    assert(active && !ended && earlier); // checks window_active_rule with check_window_active in transcript_rows::a_window_holds_its_owner_and_ends_at_its_terminal_row
}

pub fn check_feedback_page_limit() {
    let one = valid_feedback_page_limit(1);
    let most = valid_feedback_page_limit(200);
    let zero = valid_feedback_page_limit(0);
    let beyond = valid_feedback_page_limit(201);
    assert(one && most && !zero && !beyond); // checks feedback_page_limit_rule with check_feedback_page_limit in feedback_page::a_feedback_page_is_bounded_and_ordered
}

pub fn check_feedback_page_more() {
    let last = feedback_page_more(2, 2);
    let more = feedback_page_more(3, 2);
    let excess = feedback_page_more(4, 2);
    assert(last == Some(false) && more == Some(true) && excess is None); // checks feedback_page_more_rule with check_feedback_page_more in feedback_page::a_feedback_page_is_bounded_and_ordered
}

pub fn check_feedback_page_row() {
    let next = valid_feedback_page_row(4, 9, 9);
    let repeated = valid_feedback_page_row(9, 9, 9);
    let beyond = valid_feedback_page_row(4, 10, 9);
    assert(next && !repeated && !beyond); // checks feedback_page_row_rule with check_feedback_page_row in feedback_page::a_feedback_page_is_bounded_and_ordered
}

pub fn check_live_fragment_suffix() {
    let whole = live_fragment_suffix("A", 0);
    let end = live_fragment_suffix("A", 1);
    let beyond = live_fragment_suffix("A", 2);
    proof {
        reveal_strlit("A");
        assert(is_ascii("A"));
        is_ascii_spec_bytes("A");
        assert("A".spec_bytes() =~= seq![b'A']);
        encode_utf8_valid_utf8("A"@);
        is_char_boundary_start_end_of_seq("A".spec_bytes());
        assert("A".spec_bytes().skip(0) =~= seq![b'A']);
        assert("A".spec_bytes().skip(1) =~= seq![]);
    }
    assert((whole matches Some(text) && text.spec_bytes() == seq![b'A']) && (end matches Some(text) && text.spec_bytes() == seq![]) && beyond is None); // checks live_fragment_suffix_rule with check_live_fragment_suffix in live_fragment_text::the_unsent_rest_starts_at_a_character
}

}
