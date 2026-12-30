use cma_agent_manager::{bot_father_plan, public_owner_limit, unsigned_value, BotFatherPlan};
use vstd::prelude::*;

verus! {

pub open spec fn name_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 95
}

pub fn check_bot_father(binding: Option<String>, username: Option<String>) {
    let ghost input_binding = binding;
    let ghost input_username = username;
    let selected = bot_father_plan(binding, username);
    let ghost output = selected;
    let absent = bot_father_plan(Some("".to_owned()), None);
    let partial = bot_father_plan(Some("bnd_".to_owned()), None);
    let paired = bot_father_plan(Some("bnd_".to_owned()), Some("abc_1".to_owned()));

    let ghost have_binding = input_binding is Some && input_binding->0@.len() > 0;
    let ghost have_username = input_username is Some && input_username->0@.len() > 0;
    let ghost b = vstd::utf8::encode_utf8(input_binding->0@);
    let ghost u = vstd::utf8::encode_utf8(input_username->0@);
    let ghost pair_valid = have_binding && have_username && 4 <= b.len() <= 128
        && b.take(4) =~= seq![98u8, 110, 100, 95] && 5 <= u.len() <= 32
        && (forall|i: int| 0 <= i < b.len() ==> name_byte(#[trigger] b[i]))
        && (forall|i: int| 0 <= i < u.len() ==> name_byte(#[trigger] u[i]));
    let ghost exact = match output {
        BotFatherPlan::Disabled => !have_binding && !have_username,
        BotFatherPlan::Configure { binding: b, username: u } =>
            pair_valid && b@ == input_binding->0@ && u@ == input_username->0@,
        BotFatherPlan::Invalid => (have_binding || have_username) && !pair_valid,
    };
    assert(exact); // checks bot_father_plan_rule as bot_father_plan_rule with process_admission_client::check_bot_father in process_config_boundary::process_tokens_keep_their_setting_specific_grammar
    proof {
        reveal_strlit("");
        reveal_strlit("bnd_");
        reveal_strlit("abc_1");
        assert("bnd_"@ =~= seq!['b', 'n', 'd', '_']);
        assert("abc_1"@ =~= seq!['a', 'b', 'c', '_', '1']);
        assert(vstd::utf8::is_ascii_chars("bnd_"@));
        assert(vstd::utf8::is_ascii_chars("abc_1"@));
        vstd::utf8::is_ascii_chars_encode_utf8("bnd_"@);
        vstd::utf8::is_ascii_chars_encode_utf8("abc_1"@);
        let b = vstd::utf8::encode_utf8("bnd_"@);
        let u = vstd::utf8::encode_utf8("abc_1"@);
        assert(b =~= seq![98u8, 110, 100, 95]);
        assert(u =~= seq![97u8, 98, 99, 95, 49]);
        assert forall|i: int| 0 <= i < 4 implies name_byte(#[trigger] b[i]) by {
            assert(b[i] == seq![98u8, 110, 100, 95][i]);
        };
        assert forall|i: int| 0 <= i < 5 implies name_byte(#[trigger] u[i]) by {
            assert(u[i] == seq![97u8, 98, 99, 95, 49][i]);
        };
    }
    assert(absent is Disabled && partial is Invalid && paired is Configure);
}

pub fn check_public_owner_limit(raw: Option<&str>, enabled: bool) {
    let limit = public_owner_limit(raw, enabled);
    let default = public_owner_limit(None, true);
    let disabled = public_owner_limit(None, false);
    let invalid_while_off = public_owner_limit(Some("0"), false);
    let ghost bytes = vstd::utf8::encode_utf8(raw->0@);
    let ghost n = unsigned_value(bytes, 0, bytes.len() as int);
    let ghost good = raw is None || (bytes.len() > 0 && 1 <= n <= 65_535
        && forall|i: int| 0 <= i < bytes.len() ==> 48 <= #[trigger] bytes[i] <= 57);
    let ghost expectation = match limit {
        None => !good,
        Some(None) => good && !enabled,
        Some(Some(value)) => good && enabled && value as int == if raw is None { 2 } else { n },
    };
    assert(expectation); // checks public_owner_limit_rule as public_owner_limit_rule with process_admission_client::check_public_owner_limit in process_config_boundary::public_owner_limit_validates_before_it_applies
    proof {
        reveal_strlit("0");
        reveal_with_fuel(unsigned_value, 2);
        assert("0"@ =~= seq!['0']);
        assert(vstd::utf8::is_ascii_chars("0"@));
        vstd::utf8::is_ascii_chars_encode_utf8("0"@);
        let bytes = vstd::utf8::encode_utf8("0"@);
        assert(bytes =~= seq![48u8]);
        assert(unsigned_value(bytes, 0, 1) == 0);
    }
    assert(default == Some(Some(2)) && disabled == Some(None) && invalid_while_off.is_none());
}
}
