use cma_agent_manager::{comma_terminated_fields, config_comma_fields, config_nonblank, config_tokens, config_whitespace, service_list, service_token_accepted, ServiceList};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_commas(raw: &str) {
    let parts = config_comma_fields(raw);
    let ghost claim = parts@.len() >= 1 && comma_terminated_fields(parts@) == raw@.push(',')
        && forall|i: int| 0 <= i < parts@.len() ==> !(#[trigger] parts@[i])@.contains(',');
    assert(claim); // checks config_comma_fields_rule as config_comma_fields_rule with config_list_client::check_commas in scalar_boundary::service_id_boundaries
    let example = config_comma_fields("");
    proof { reveal_strlit(""); reveal_with_fuel(comma_terminated_fields, 2); }
    assert(example@.len() > 0);
}

pub fn check_nonblank(raw: &str) {
    let result = config_nonblank(raw);
    let ghost observed = result;
    let ghost claim = match observed {
        None => forall|i: int| 0 <= i < raw@.len() ==> (#[trigger] raw@[i]).is_whitespace(),
        Some(value) => value@.len() > 0 && !value@[0].is_whitespace() && !value@.last().is_whitespace(),
    };
    assert(claim); // checks config_nonblank_rule as config_nonblank_rule with config_list_client::check_nonblank in scalar_boundary::service_id_boundaries
    let blank = "";
    let padded = " a ";
    let empty = config_nonblank(blank);
    let trimmed = config_nonblank(padded);
    proof {
        reveal_strlit("");
        reveal_strlit(" a ");
        reveal_strlit("a");
        assert(blank@.len() == 0);
        assert(padded@.len() == 3 && padded@[0] == ' ' && padded@[1] == 'a' && padded@[2] == ' ');
        assert(!config_whitespace(padded@, 0, 3));
        assert(padded@.subrange(1, 2) =~= "a"@);
        if trimmed is Some {
            let (low, high) = choose|low: int, high: int| #![trigger padded@.subrange(low, high)]
                0 <= low < high <= padded@.len()
                && !padded@[low].is_whitespace() && !padded@[high - 1].is_whitespace()
                && trimmed->0@ == padded@.subrange(low, high);
            assert(low == 1 && high == 2);
        }
    }
    assert(empty is None && trimmed is Some && trimmed->0@ == "a"@);
}

pub fn check_config_tokens() {
    let raw = "";
    let empty = config_tokens(raw);
    proof {
        reveal_strlit("");
        assert(raw@.len() == 0);
    }
    assert(empty.len() == 0); // checks config_tokens_rule as config_tokens_rule with config_list_client::check_config_tokens in scalar_boundary::service_id_boundaries
}

pub fn check_services() {
    let duplicates: &[&str] = &["x", "x"];
    let invalid: &[&str] = &["*", "x"];
    let absent: &[&str] = &[];
    let repeated = service_list(duplicates);
    let bad = service_list(invalid);
    let empty = service_list(absent);
    proof {
        reveal_strlit("x");
        reveal_strlit("*");
        assert(duplicates@ =~= seq!["x", "x"]);
        assert(invalid@ =~= seq!["*", "x"]);
        assert(absent@ =~= Seq::<&str>::empty());
        assert("x"@ =~= seq!['x']);
        assert("*"@ =~= seq!['*']);
        assert(vstd::utf8::is_ascii_chars("x"@) && vstd::utf8::is_ascii_chars("*"@));
        vstd::utf8::is_ascii_chars_encode_utf8("x"@);
        vstd::utf8::is_ascii_chars_encode_utf8("*"@);
        assert("x".spec_bytes() =~= seq![120u8]);
        assert("*".spec_bytes() =~= seq![42u8]);
        assert(service_token_accepted("x"));
        assert(!service_token_accepted("*"));
        let bytes = duplicates@.map_values(|token: &str| token.spec_bytes());
        assert(bytes =~= seq![seq![120u8], seq![120u8]]);
        bytes.to_set_ensures();
        assert(bytes.to_set() =~= Set::empty().insert(seq![120u8]));
        assert(bytes.to_set().len() == 1);
        let no_bytes = absent@.map_values(|token: &str| token.spec_bytes());
        no_bytes.to_set_ensures();
        assert(no_bytes.to_set() =~= Set::<Seq<u8>>::empty());
    }
    let ghost refused_first = match bad {
        ServiceList::Invalid(token) => token@ == "*"@,
        _ => false,
    };
    assert(repeated is Valid && refused_first && empty is Count); // checks service_list_rule as service_list_rule with config_list_client::check_services in scalar_boundary::service_id_boundaries
}
}
