use cma_core_store::agent_access_requests::collections::{byte_order_matches, first_divergence, same_prefix};
use cma_core_store::agent_command_worker_store::scan_rules::{
    inside_frontier, listed_page, scan_cursor_goes_on, scan_frontier, Frontier,
};
use vstd::{
    prelude::*,
    utf8::{encode_utf8, is_ascii_chars, is_ascii_chars_encode_utf8},
};

verus! {
    /// The empty text comes before one digit, and one digit before a greater one.
    proof fn digits_precede(left: Seq<u8>, right: Seq<u8>)
        requires left.len() <= 1, right.len() <= 1,
        ensures byte_order_matches(left, right, true) <==> (left.len() < right.len() || (left.len() == 1 && right.len() == 1 && left[0] < right[0])),
    {
        assert(same_prefix(left, right, 0));
        if left.len() == 1 && right.len() == 1 && left[0] < right[0] { assert(first_divergence(left, right, 0)); }
    }

    proof fn order_of_the_examples()
        ensures
            forall|a: &str, b: &str| (a@ == ""@ || a@ == "1"@ || a@ == "2"@) && (b@ == ""@ || b@ == "1"@ || b@ == "2"@)
                ==> (#[trigger] byte_order_matches(encode_utf8(a@), encode_utf8(b@), true) <==> a@.len() < b@.len() || (a@ == "1"@ && b@ == "2"@)),
    {
        reveal_strlit(""); reveal_strlit("1"); reveal_strlit("2");
        assert(is_ascii_chars(""@) && is_ascii_chars("1"@) && is_ascii_chars("2"@));
        is_ascii_chars_encode_utf8(""@); is_ascii_chars_encode_utf8("1"@); is_ascii_chars_encode_utf8("2"@);
        let (none, one, two) = (encode_utf8(""@), encode_utf8("1"@), encode_utf8("2"@));
        assert(none =~= seq![] && one =~= seq![49u8] && two =~= seq![50u8]);
        assert("1"@[0] != "2"@[0]);
        digits_precede(none, none); digits_precede(none, one); digits_precede(none, two);
        digits_precede(one, none); digits_precede(one, one); digits_precede(one, two);
        digits_precede(two, none); digits_precede(two, one); digits_precede(two, two);
    }

    pub fn a_scan_only_goes_forward() {
        proof { order_of_the_examples(); reveal_strlit(""); reveal_strlit("1"); reveal_strlit("2"); assert("1"@[0] != "2"@[0]); }
        let over = scan_cursor_goes_on(Some("1"), Some("2"), None);
        let after = scan_cursor_goes_on(Some("1"), Some("2"), Some("2"));
        let sparse = scan_cursor_goes_on(Some("1"), None, Some("2"));
        let empty = scan_cursor_goes_on(None, None, Some(""));
        let again = scan_cursor_goes_on(Some("1"), None, Some("1"));
        let short = scan_cursor_goes_on(None, Some("2"), Some("1"));
        assert(over && after && sparse && !empty && !again && !short); // checks scan_cursor_rule with command_scan_client::a_scan_only_goes_forward in command_scan::a_scan_only_goes_forward
    }

    pub fn only_a_full_list_goes_on() {
        proof { reveal_strlit("1"); reveal_strlit("2"); assert("1"@[0] != "2"@[0]); }
        let whole = listed_page(2, 2, Some("2"), None);
        let more = listed_page(2, 2, Some("2"), Some("2"));
        let wide = listed_page(2, 3, Some("2"), None);
        let part = listed_page(2, 1, Some("1"), Some("1"));
        let moved = listed_page(2, 2, Some("2"), Some("1"));
        let empty = listed_page(0, 0, None, Some("1"));
        assert(whole && more && !wide && !part && !moved && !empty); // checks listed_page_rule with command_scan_client::only_a_full_list_goes_on in command_scan::only_a_full_list_goes_on
    }

    pub fn the_scan_behind_sets_the_frontier() {
        proof { order_of_the_examples(); reveal_strlit("1"); reveal_strlit("2"); assert("1"@[0] != "2"@[0]); }
        let over = scan_frontier(None, None);
        let first = scan_frontier(Some("1"), Some("2"));
        let second = scan_frontier(Some("2"), Some("1"));
        let same = scan_frontier(Some("1"), Some("1"));
        let only_first = scan_frontier(Some("2"), None);
        let only_second = scan_frontier(None, Some("2"));
        assert(over is Open && first is First && second is Second && same is First && only_first is First && only_second is Second); // checks scan_frontier_rule with command_scan_client::the_scan_behind_sets_the_frontier in command_scan::the_scan_behind_sets_the_frontier
    }

    pub fn a_row_counts_up_to_the_frontier() {
        proof { order_of_the_examples(); reveal_strlit("1"); reveal_strlit("2"); assert("1"@[0] != "2"@[0]); }
        let open = inside_frontier("2", None);
        let at = inside_frontier("2", Some("2"));
        let before = inside_frontier("1", Some("2"));
        let after = inside_frontier("2", Some("1"));
        assert(open && at && before && !after); // checks inside_frontier_rule with command_scan_client::a_row_counts_up_to_the_frontier in command_scan::a_row_counts_up_to_the_frontier
    }
}
