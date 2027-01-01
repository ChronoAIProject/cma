use cma_sandbox_ops::lifecycle_request_text_rules::{lifecycle_request_message, lifecycle_request_name};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_lifecycle_request_name_rule() {
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        is_ascii_spec_bytes("a");
        assert("a".spec_bytes() =~= seq![97u8]);
        reveal_strlit("a ");
        assert("a "@ =~= seq!['a', ' ']);
        is_ascii_spec_bytes("a ");
        assert("a ".spec_bytes() =~= seq![97u8, 32u8]);
        reveal_strlit(" a");
        assert(" a"@ =~= seq![' ', 'a']);
        is_ascii_spec_bytes(" a");
        assert(" a".spec_bytes() =~= seq![32u8, 97u8]);
        reveal_strlit("A\0B");
        assert("A\0B"@ =~= seq!['A', '\0', 'B']);
        is_ascii_spec_bytes("A\0B");
        assert("A\0B".spec_bytes() =~= seq![65u8, 0u8, 66u8]);
        reveal_strlit("");
        assert(""@ =~= Seq::<char>::empty());
        is_ascii_spec_bytes("");
        assert("".spec_bytes() =~= Seq::<u8>::empty());
    }
    let valid = lifecycle_request_name("a");
    let trailing = lifecycle_request_name("a ");
    let leading = lifecycle_request_name(" a");
    let embedded_control = lifecycle_request_name("A\0B");
    let empty = lifecycle_request_name("");
    assert(valid && !trailing && !leading && !embedded_control && !empty); // checks lifecycle_request_name_rule with lifecycle_request_text_client::check_lifecycle_request_name_rule in lifecycle_validation::request_name_checks_both_utf8_and_scalar_edges
}

pub fn check_lifecycle_request_message_rule() {
    proof {
        reveal_strlit(" ");
        assert(" "@ =~= seq![' ']);
        is_ascii_spec_bytes(" ");
        assert(" ".spec_bytes() =~= seq![32u8]);
        reveal_strlit("ab");
        assert("ab"@ =~= seq!['a', 'b']);
        is_ascii_spec_bytes("ab");
        assert("ab".spec_bytes() =~= seq![97u8, 98u8]);
    }
    let absent = lifecycle_request_message(None, 0);
    let blank = lifecycle_request_message(Some(" "), 1);
    let exact = lifecycle_request_message(Some("ab"), 2);
    let over = lifecycle_request_message(Some("ab"), 1);
    assert(absent && !blank && exact && !over); // checks lifecycle_request_message_rule with lifecycle_request_text_client::check_lifecycle_request_message_rule in lifecycle_validation::request_message_checks_utf8_bytes_and_unicode_blankness
}

}
