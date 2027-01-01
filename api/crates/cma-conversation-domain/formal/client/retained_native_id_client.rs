use cma_conversation_domain::retained_text::valid_retained_native_id;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_retained_native_id(id: &str) {
    let valid = valid_retained_native_id(id);
    let accepted = valid_retained_native_id(" native ");
    let blank = valid_retained_native_id(" ");
    let empty = valid_retained_native_id("");
    proof {
        reveal_strlit(" native ");
        reveal_strlit(" ");
        reveal_strlit("");
        assert(" native "@ =~= seq![' ', 'n', 'a', 't', 'i', 'v', 'e', ' ']);
        assert(" "@ =~= seq![' ']);
        assert(""@.len() == 0);
        assert(!'n'.is_whitespace() && ' '.is_whitespace());
        reveal_with_fuel(vstd::utf8::encode_utf8, 10);
        assert(" native ".spec_bytes().len() == 8);
    }
    let ghost bound = valid ==> id.spec_bytes().len() <= 512 && id@.len() > 0;
    assert(bound && accepted && !blank && !empty); // checks retained_native_id_rule with retained_native_id_client::check_retained_native_id in turn_fact_rules::turn_facts_keep_response_before_turn_refusals
}

}
