use cma_api_conversation::{
    agui_query_position, agui_reconnect_position, decimal_value, event_cursor, event_query_fits,
    initial_paged_replay, launch_step, page_cursor, parse_decimal, parse_decimal_bytes,
    percent_triplet_at, responses_replay_cursor, snapshot_limit, tail_query, valid_incarnation,
    well_formed_percent_encoding, CursorRefusal, ReplayHeader, ReplayRefusal, TailHeader,
    TailRefusal,
};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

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

    pub fn check_tail_query() {
        let invalid_follow = tail_query(None, Some("ag1.fixture.1"), TailHeader::Invalid);
        assert(invalid_follow == Err(TailRefusal::Query)); // checks tail_query_rule with check_tail_query in agent_event_query_refuses_invalid_follow_and_conflicting_cursor_sources
        let repeated = tail_query(Some(false), None, TailHeader::Repeated);
        assert(repeated == Err(TailRefusal::Query));
        let conflict = tail_query(Some(false), Some("ag1.fixture.1"), TailHeader::Cursor("ag1.fixture.2"));
        proof! {
            reveal_strlit("ag1.fixture.1");
            reveal_strlit("ag1.fixture.2");
        }
        assert(conflict == Err(TailRefusal::Cursor));
        let matching = tail_query(Some(false), Some("ag1.fixture.1"), TailHeader::Cursor("ag1.fixture.1"));
        assert(matching == Ok((Some("ag1.fixture.1"), false)));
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

    pub fn check_decimal_string() {
        reveal_with_fuel(decimal_value, 4);
        proof! {
            reveal_strlit("12");
            reveal_strlit("01");
            assert("12"@ =~= seq!['1', '2']);
            assert("01"@ =~= seq!['0', '1']);
            is_ascii_spec_bytes("12");
            is_ascii_spec_bytes("01");
            assert("12".spec_bytes() =~= seq![49u8, 50u8]);
            assert("01".spec_bytes() =~= seq![48u8, 49u8]);
        }
        let value = parse_decimal("12");
        assert(value == Some(12)); // checks decimal_string_rule with check_decimal_string in agui_decimal_cursor_overflow_is_refused
        let leading_zero = parse_decimal("01");
        assert(leading_zero.is_none());
    }

    pub fn check_percent_encoding() {
        let incomplete = [b'%', b'3'];
        assert(!percent_triplet_at(incomplete@, 0));
        let refused = well_formed_percent_encoding(&incomplete);
        assert(!refused); // checks percent_encoding_rule with check_percent_encoding in agui_launch_replay_checks_percent_encoded_query_fields

        let well_formed = [b'%', b'6', b'c'];
        assert forall|i: int| 0 <= i < well_formed@.len() implies #[trigger] percent_triplet_at(well_formed@, i) by {
            assert(well_formed@ == seq![b'%', b'6', b'c']);
        }
        let accepted = well_formed_percent_encoding(&well_formed);
        assert(accepted);

        let non_hex = [b'%', b'3', b'g'];
        assert(!percent_triplet_at(non_hex@, 0));
        let refused = well_formed_percent_encoding(&non_hex);
        assert(!refused);
    }
}
