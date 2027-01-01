use cma_agent_manager::{
    admission_cohort_entries_valid, bot_father_plan, comma_count,
    public_owner_limit, split_admission_cohort,
    unsigned_value, BotFatherPlan,
};
use vstd::prelude::*;

verus! {

pub open spec fn name_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 95
}

proof fn lemma_comma_count_matches_multiset(bytes: Seq<u8>)
    ensures comma_count(bytes) == bytes.to_multiset().count(44u8),
    decreases bytes.len(),
{
    broadcast use vstd::multiset::group_multiset_axioms;
    reveal_with_fuel(comma_count, 2);
    if bytes.len() == 0 {
        assert(bytes =~= Seq::<u8>::empty());
        bytes.to_multiset_ensures();
    } else {
        let rest = bytes.drop_first();
        lemma_comma_count_matches_multiset(rest);
        assert(bytes =~= rest.insert(0, bytes[0]));
        vstd::seq_lib::to_multiset_insert(rest, 0, bytes[0]);
    }
}

pub fn check_comma_split(value: &str) {
    let split = split_admission_cohort(value);
    let ghost separators = vstd::utf8::encode_utf8(value@).to_multiset().count(44u8);
    let ghost observed = split;
    let ghost expected = match observed {
        None => separators >= 16,
        Some(parts) => separators < 16 && parts@.len() == separators + 1
            && forall|i: int| 0 <= i < parts@.len() ==>
                !vstd::utf8::encode_utf8((#[trigger] parts@[i])@).contains(44u8),
    };
    proof { lemma_comma_count_matches_multiset(vstd::utf8::encode_utf8(value@)); }
    assert(expected); // checks admission_cohort_split_rule as admission_cohort_split_rule with process_admission_client::check_comma_split in process_config_boundary::process_tokens_keep_their_setting_specific_grammar
}

proof fn repeated_comma_count(count: nat)
    ensures cma_agent_manager::comma_count(Seq::new(count, |_: int| 44u8)) == count,
    decreases count,
{
    let bytes = Seq::new(count, |_: int| 44u8);
    reveal_with_fuel(cma_agent_manager::comma_count, 2);
    if count != 0 {
        let prior = (count - 1) as nat;
        repeated_comma_count(prior);
        assert(bytes.drop_first() =~= Seq::new(prior, |_: int| 44u8));
    }
}

pub fn check_comma_split_examples() {
    let empty_fields = split_admission_cohort(",");
    let refused = split_admission_cohort(",,,,,,,,,,,,,,,,");
    proof {
        reveal_strlit(",");
        reveal_strlit(",,,,,,,,,,,,,,,,");
        let one = ","@;
        let sixteen = ",,,,,,,,,,,,,,,,"@;
        assert(one =~= Seq::new(1, |i| ','));
        assert(sixteen =~= Seq::new(16, |i| ','));
        assert(vstd::utf8::is_ascii_chars(one));
        vstd::utf8::is_ascii_chars_encode_utf8(one);
        assert(vstd::utf8::is_ascii_chars(sixteen)) by {
            assert forall|i: int| 0 <= i < sixteen.len() implies (#[trigger] sixteen[i]) as u32 <= 127 by {
                assert(sixteen[i] == ',');
            };
        };
        vstd::utf8::is_ascii_chars_encode_utf8(sixteen);
        repeated_comma_count(1);
        repeated_comma_count(16);
        let one_byte = vstd::utf8::encode_utf8(one);
        let sixteen_bytes = vstd::utf8::encode_utf8(sixteen);
        let one_comma = Seq::new(1, |_: int| 44u8);
        let sixteen_commas = Seq::new(16, |_: int| 44u8);
        assert(one_byte =~= one_comma);
        assert(sixteen_bytes =~= sixteen_commas);
        assert(cma_agent_manager::comma_count(one_byte) == cma_agent_manager::comma_count(one_comma));
        assert(cma_agent_manager::comma_count(sixteen_bytes) == cma_agent_manager::comma_count(sixteen_commas));
        assert(cma_agent_manager::comma_count(one_byte) == 1);
        assert(cma_agent_manager::comma_count(sixteen_bytes) == 16);
        assert(empty_fields is Some && empty_fields->0@.len() == 2 && refused is None);
    }
}

pub fn check_admission_cohort(entries: &[&str]) {
    let accepted = admission_cohort_entries_valid(entries);
    let ghost tokens_valid = forall|i: int| 0 <= i < entries.len() ==> {
        let token = vstd::utf8::encode_utf8((#[trigger] entries@[i])@);
        5 <= token.len() <= 128 && token.take(4) =~= seq![97u8, 103, 116, 95]
            && forall|j: int| 0 <= j < token.len() ==> name_byte(#[trigger] token[j])
    };
    let ghost distinct = forall|i: int, j: int| #![trigger entries@[i], entries@[j]]
        0 <= i < j < entries.len() ==> entries@[i]@ != entries@[j]@;
    assert(accepted == (entries.len() <= 16 && tokens_valid && distinct)); // checks admission_cohort_entries_rule as admission_cohort_entries_rule with process_admission_client::check_admission_cohort in process_config_boundary::process_tokens_keep_their_setting_specific_grammar
}

pub fn check_admission_examples() {
    let single = admission_cohort_entries_valid(&["agt_a"]);
    let repeated = admission_cohort_entries_valid(&["agt_a", "agt_a"]);
    let empty = admission_cohort_entries_valid(&[]);
    proof {
        reveal_strlit("agt_a");
        let text = "agt_a"@;
        assert(text =~= seq!['a', 'g', 't', '_', 'a']);
        assert(vstd::utf8::is_ascii_chars(text));
        vstd::utf8::is_ascii_chars_encode_utf8(text);
        let bytes = vstd::utf8::encode_utf8(text);
        assert(bytes =~= seq![97u8, 103, 116, 95, 97]);
        assert forall|i: int| 0 <= i < 5 implies name_byte(#[trigger] bytes[i]) by {
            assert(bytes[i] == seq![97u8, 103, 116, 95, 97][i]);
        };
    }
    assert(single && !repeated && empty);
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
