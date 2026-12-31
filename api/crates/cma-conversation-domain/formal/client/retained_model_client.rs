use cma_conversation_domain::retained_text::valid_retained_model;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_retained_model(model: Option<&str>) {
    let valid = valid_retained_model(model);
    let absent = valid_retained_model(None);
    let empty = valid_retained_model(Some(""));
    let model_name = valid_retained_model(Some("A B"));
    let padded = valid_retained_model(Some(" A"));
    let control = valid_retained_model(Some("A\u{7f}B"));
    proof {
        reveal_strlit("");
        reveal_strlit("A B");
        reveal_strlit(" A");
        reveal_strlit("A\u{7f}B");
        assert("A B"@ =~= seq!['A', ' ', 'B']);
        assert(" A"@ =~= seq![' ', 'A']);
        assert("A\u{7f}B"@ =~= seq!['A', '\u{7f}', 'B']);
        reveal_with_fuel(vstd::utf8::encode_utf8, 5);
        assert(""@.len() == 0);
        assert("A B".spec_bytes().len() == 3);
        assert(!'A'.is_whitespace() && !'B'.is_whitespace() && ' '.is_whitespace());
        assert forall |i: int| 0 <= i < "A B"@.len() implies {
            let scalar = #[trigger] "A B"@[i];
            (scalar as u32) >= 32 && !((scalar as u32) >= 127 && (scalar as u32) < 160)
        } by {
            assert(i == 0 || i == 1 || i == 2);
        }
        assert(" A"@[0] == ' ');
        assert("A\u{7f}B"@[1] == '\u{7f}');
    }
    let ghost bound = valid && model is Some ==> model->Some_0.spec_bytes().len() <= 256;
    assert(bound && absent && empty && model_name && !padded && !control); // checks retained_model_rule with retained_model_client::check_retained_model in turn_fact_rules::turn_facts_keep_response_before_turn_refusals
}

}
