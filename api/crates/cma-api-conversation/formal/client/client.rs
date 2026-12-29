use cma_api_conversation::{
    agui_query_position, agui_reconnect_position, decimal_value, event_cursor, event_query_fits,
    initial_paged_replay, launch_step, page_cursor, parse_decimal_bytes, responses_replay_cursor,
    snapshot_limit, valid_incarnation, CursorRefusal, ReplayHeader, ReplayRefusal,
};
use vstd::prelude::*;

verus! {
    pub fn check_agui_position() {
        let result = agui_query_position(Some(15), Some(13), Some(3));
        assert(result == Some((15, Some(13)))); // checks agui_position with check_agui_position in agui_refuses_conflicting_replay_positions
        let conflict = agui_query_position(Some(16), Some(13), Some(3));
        assert(conflict.is_none());
        let overflow = agui_query_position(None, Some(2), Some(u64::MAX));
        assert(overflow.is_none());
    }

    pub fn check_agui_reconnect() {
        let result = agui_reconnect_position(15, Some(13), Some(12));
        assert(result == Some(12)); // checks agui_resume with check_agui_reconnect in agui_refuses_conflicting_replay_positions
        let before_turn = agui_reconnect_position(15, Some(13), Some(11));
        assert(before_turn.is_none());
    }

    pub fn check_event_cursor() {
        let result = event_cursor(Some(20), 10, false);
        assert(result == Err(CursorRefusal::WrongIncarnation)); // checks event_cursor_rule with check_event_cursor in agent_event_refuses_a_foreign_cursor_before_its_bound
        let malformed = event_cursor(None, 10, false);
        assert(malformed == Err(CursorRefusal::Malformed));
        let at_head = event_cursor(Some(10), 10, true);
        assert(at_head == Ok(10));
    }

    pub fn check_page_cursor() {
        let result = page_cursor(Some(20), Some(20), 10, true);
        assert(result == Err(CursorRefusal::Malformed)); // checks page_cursor_rule with check_page_cursor in agent_page_refuses_reversed_range_before_its_bound
        let wrong_incarnation = page_cursor(Some(20), Some(20), 10, false);
        assert(wrong_incarnation == Err(CursorRefusal::WrongIncarnation));
        let at_head = page_cursor(Some(9), Some(10), 10, true);
        assert(at_head == Ok((10, 9)));
    }

    pub fn check_incarnation() {
        let result = valid_incarnation(&[b'f'; 64]);
        assert(result); // checks incarnation_rule with check_incarnation in agent_event_refuses_an_uppercase_incarnation
        let letters: [u8; 64] = [b'F'; 64];
        let uppercase = valid_incarnation(&letters);
        assert(letters@[0] == 70);
        assert(!uppercase);
        let short = valid_incarnation(&[b'f'; 63]);
        assert(!short);
    }

    pub fn check_responses_replay() {
        let refusal = responses_replay_cursor(Err(()), ReplayHeader::Multiple);
        assert(refusal == Err(ReplayRefusal::Query)); // checks responses_replay_rule with check_responses_replay in responses_replay_preserves_typed_refusal_order
        let conflict = responses_replay_cursor(Ok(Some(9)), ReplayHeader::Sequence(10));
        assert(conflict == Err(ReplayRefusal::Disagreement));
        let accepted = responses_replay_cursor(Ok(Some(10)), ReplayHeader::Sequence(10));
        assert(accepted == Ok(Some(10)));
    }

    pub fn check_event_query() {
        let fits = event_query_fits(1024);
        assert(fits); // checks event_query_rule with check_event_query in agent_event_query_and_snapshot_limit_are_bounded
        let too_many = event_query_fits(1025);
        assert(!too_many);
    }

    pub fn check_snapshot_limit() {
        let limit = snapshot_limit(Some(200));
        assert(limit == Some(200)); // checks snapshot_limit_rule with check_snapshot_limit in agent_event_query_and_snapshot_limit_are_bounded
        let too_many = snapshot_limit(Some(201));
        assert(too_many.is_none());
        let zero = snapshot_limit(Some(0));
        assert(zero.is_none());
    }

    pub fn check_initial_paged_replay() {
        let full = initial_paged_replay(Some(u64::MAX));
        assert(full.is_none()); // checks initial_paged_replay_rule with check_initial_paged_replay in responses_paged_replay_refuses_a_cursor_without_a_successor
        let last = initial_paged_replay(Some(u64::MAX - 1));
        assert(last == Some(u64::MAX));
        let first = initial_paged_replay(None);
        assert(first == Some(0));
    }

    pub fn check_launch_step() {
        let duplicate = launch_step(7, true, 7);
        assert(duplicate.is_none()); // checks launch_step_rule with check_launch_step in agui_launch_replay_refuses_unordered_rows
        let foreign = launch_step(7, false, 8);
        assert(foreign.is_none());
        let after_gap = launch_step(7, true, 10);
        assert(after_gap == Some(10));
    }

    pub fn check_decimal_cursor() {
        reveal_with_fuel(decimal_value, 22);
        let bytes = [49u8, 50u8];
        let result = parse_decimal_bytes(&bytes);
        assert(bytes@ == seq![49u8, 50u8]);
        assert(result == Some(12)); // checks decimal_cursor_rule with check_decimal_cursor in agui_decimal_cursor_overflow_is_refused
        let padded = [48u8, 48u8];
        let result = parse_decimal_bytes(&padded);
        assert(padded@ == seq![48u8, 48u8]);
        assert(result.is_none());
        let max = [49u8, 56u8, 52u8, 52u8, 54u8, 55u8, 52u8, 52u8, 48u8, 55u8, 51u8, 55u8, 48u8, 57u8, 53u8, 53u8, 49u8, 54u8, 49u8, 53u8];
        let result = parse_decimal_bytes(&max);
        assert(max@ == seq![49u8, 56u8, 52u8, 52u8, 54u8, 55u8, 52u8, 52u8, 48u8, 55u8, 51u8, 55u8, 48u8, 57u8, 53u8, 53u8, 49u8, 54u8, 49u8, 53u8]);
        assert(result == Some(u64::MAX));
    }
}
