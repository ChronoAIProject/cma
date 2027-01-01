use cma_core_store::agent_access_requests::collections::{byte_order_matches, first_divergence, same_prefix};
use cma_core_store::agent_command_worker_store::rules::{page_rows, row_is_next, PageRows};
use vstd::{
    prelude::*,
    utf8::{encode_utf8, is_ascii_chars, is_ascii_chars_encode_utf8},
};

verus! {
    pub fn one_more_row_shows_that_the_page_goes_on(rows: usize) {
        let full = page_rows(200, 200);
        let more = page_rows(200, 201);
        let several = page_rows(200, 202);
        let any = page_rows(7, rows);
        let without_room = page_rows(0, 1);
        assert(full == PageRows::Complete && more == PageRows::EndsAt(199) && several == PageRows::TooMany && (any == PageRows::Complete) == (rows <= 7) && (any == PageRows::EndsAt(6)) == (rows == 8) && (any == PageRows::TooMany) == (rows > 8) && without_room == PageRows::TooMany); // checks page_rows_rule with command_work_page_client::one_more_row_shows_that_the_page_goes_on in command_work_page::one_more_row_shows_that_the_page_goes_on
    }

    /// Texts of one digit are ordered as their digits.
    proof fn digits_precede(left: Seq<u8>, right: Seq<u8>)
        requires left.len() == 1, right.len() == 1,
        ensures byte_order_matches(left, right, true) <==> left[0] < right[0],
    {
        assert(same_prefix(left, right, 0));
        if left[0] < right[0] { assert(first_divergence(left, right, 0)); }
    }

    pub fn open_commands_follow_each_other(ended: bool) {
        proof {
            reveal_strlit("1"); reveal_strlit("2");
            assert(is_ascii_chars("1"@) && is_ascii_chars("2"@));
            is_ascii_chars_encode_utf8("1"@); is_ascii_chars_encode_utf8("2"@);
            let (one, two) = (encode_utf8("1"@), encode_utf8("2"@));
            assert(one =~= seq![49u8] && two =~= seq![50u8]);
            digits_precede(one, two); digits_precede(two, one); digits_precede(one, one);
        }
        let first = row_is_next(ended, None, "1");
        let later = row_is_next(ended, Some("1"), "2");
        let repeated = row_is_next(false, Some("1"), "1");
        let earlier = row_is_next(false, Some("2"), "1");
        assert(first == !ended && later == !ended && !repeated && !earlier); // checks page_row_rule with command_work_page_client::open_commands_follow_each_other in command_work_page::open_commands_follow_each_other
    }
}
