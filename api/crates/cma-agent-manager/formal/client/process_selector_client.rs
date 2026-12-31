use cma_agent_manager::{audit_subject_valid, suggestion_target_separator};
use vstd::prelude::*;

verus! {

pub fn check_subject(raw: &str) {
    let valid = audit_subject_valid(raw);
    let clean = audit_subject_valid("a b");
    let leading = audit_subject_valid(" service");
    let trailing = audit_subject_valid("service ");
    let controls = audit_subject_valid("a\u{007f}b");
    proof {
        reveal_strlit("a b");
        reveal_strlit(" service");
        reveal_strlit("service ");
        reveal_strlit("a\u{007f}b");
        let sample = "a b"@;
        assert(sample =~= seq!['a', ' ', 'b']);
        assert(vstd::utf8::is_ascii_chars(sample));
        vstd::utf8::is_ascii_chars_encode_utf8(sample);
        assert(vstd::utf8::encode_utf8(sample).len() == 3);
        assert(" service"@.first().is_whitespace());
        assert("service "@.last().is_whitespace());
        assert("a\u{007f}b"@[1] as u32 == 127);
        assert forall|i: int| 0 <= i < sample.len() implies {
            let code = (#[trigger] sample[i]) as u32;
            32 <= code < 127
        } by {
            assert(i == 0 || i == 1 || i == 2);
        };
    }
    assert(valid == (1 <= raw.len() <= 256 && raw@.len() != 0 && !raw@[0].is_whitespace() && !raw@[raw@.len() - 1].is_whitespace() && forall|i: int| 0 <= i < raw@.len() ==> { let code = (#[trigger] raw@[i]) as u32; 32 <= code < 127 || 159 < code })); // checks audit_subject_rule as audit_subject_rule with process_selector_client::check_subject in process_config_boundary::audit_subject_keeps_exact_unicode_input
    assert(clean && !leading && !trailing && !controls);
}

pub fn check_suggestion_pair(raw: &[u8]) {
    let actual = suggestion_target_separator(raw);
    let supplied = [
        115, 98, 120, 95, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48,
        48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48,
        48, 48, 48, 49, 44, 97, 103, 116, 95, 48, 48, 48, 48, 48, 48, 48,
        48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48,
        48, 48, 48, 48, 48, 48, 48, 48, 50,
    ];
    let good = suggestion_target_separator(&supplied);
    let empty = suggestion_target_separator(&[]);
    let ghost sandbox = raw@.take(36);
    let ghost agent = raw@.skip(37);
    let ghost correct = raw.len() == 73 && raw@[36] == 44
        && sandbox[0] == 115 && sandbox[1] == 98 && sandbox[2] == 120 && sandbox[3] == 95
        && agent[0] == 97 && agent[1] == 103 && agent[2] == 116 && agent[3] == 95
        && (forall|i: int| 4 <= i < 36
            ==> 48 <= #[trigger] sandbox[i] <= 57 || 97 <= sandbox[i] <= 102)
        && (forall|i: int| 4 <= i < 36
            ==> 48 <= #[trigger] agent[i] <= 57 || 97 <= agent[i] <= 102);
    let ghost expected = if correct { Some(36usize) } else { None };
    assert(actual == expected); // checks suggestion_target_rule as suggestion_target_rule with process_selector_client::check_suggestion_pair in process_config_boundary::staging_settings_keep_the_exact_environment_and_id_order
    proof {
        let sandbox = supplied@.take(36);
        let agent = supplied@.skip(37);
        assert forall|i: int| 4 <= i < 36 implies
            48 <= #[trigger] sandbox[i] <= 57 by {
            assert(sandbox[i] == supplied@[i]);
        };
        assert forall|i: int| 4 <= i < 36 implies
            48 <= #[trigger] agent[i] <= 57 by {
            assert(agent[i] == supplied@[37 + i]);
        };
    }
    assert(good == Some(36) && empty.is_none());
}
}
