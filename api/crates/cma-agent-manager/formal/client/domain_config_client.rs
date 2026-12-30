use cma_agent_manager::{legal_terms_separators, replica_origin_valid, OriginParts};
use vstd::prelude::*;

verus! {

pub fn check_replica_origin(raw: &str, parts: &OriginParts<'_>) {
    let valid = replica_origin_valid(raw, parts);
    let accepted = replica_origin_valid("http://example.test", &OriginParts {
        scheme: "http", path: "/", host_present: true, username_empty: true,
        password_present: false, query_present: false, fragment_present: false,
    });
    let rejected = replica_origin_valid("http://example.test/path", &OriginParts {
        scheme: "http", path: "/path", host_present: true, username_empty: true,
        password_present: false, query_present: false, fragment_present: false,
    });
    let ghost valid_scheme = parts.scheme@ == "http"@ || parts.scheme@ == "https"@;
    let ghost clean = parts.username_empty && !parts.password_present
        && !parts.query_present && !parts.fragment_present;
    assert(valid == (raw.len() <= 2_048 && valid_scheme && clean && parts.host_present && parts.path@ == "/"@)); // checks replica_origin_rule as replica_origin_rule with domain_config_client::check_replica_origin in domain_config_boundary::replicas_preserve_lookup_order_and_relay_bounds
    proof {
        reveal_strlit("http://example.test");
        reveal_strlit("http");
        reveal_strlit("/");
        reveal_strlit("/path");
        let sample = "http://example.test"@;
        assert(sample.len() == 19);
        assert(vstd::utf8::is_ascii_chars(sample));
        vstd::utf8::is_ascii_chars_encode_utf8(sample);
        assert(vstd::utf8::encode_utf8(sample).len() == 19);
        assert("/path"@ != "/"@);
    }
    assert(accepted && !rejected);
}

pub fn check_legal_terms_separators(raw: &[u8]) {
    let separators = legal_terms_separators(raw);
    let good: &[u8] = &[32, 32, 97];
    let bad: &[u8] = &[32, 32, 97, 32];
    let pair = legal_terms_separators(good);
    let absent = legal_terms_separators(bad);
    let ghost expected = match separators {
        Some((left, right)) => {
            &&& left < right < raw.len()
            &&& raw@[left as int] == 32
            &&& raw@[right as int] == 32
            &&& forall|i: int| 0 <= i < raw.len() && #[trigger] raw@[i] == 32 ==>
                i == left as int || i == right as int
        },
        None => !(exists|left: int, right: int|
            0 <= left < right < raw.len()
            && #[trigger] raw@[left] == 32 && #[trigger] raw@[right] == 32
            && forall|i: int| 0 <= i < raw.len() && #[trigger] raw@[i] == 32 ==> i == left || i == right),
    };
    assert(expected); // checks legal_terms_separators_rule as legal_terms_separators_rule with domain_config_client::check_legal_terms_separators in domain_config_boundary::legal_terms_keep_field_order_and_error_precedence
    proof {
        assert(good@ =~= seq![32u8, 32, 97]);
        assert(bad@ =~= seq![32u8, 32, 97, 32]);
        assert forall|i: int| 0 <= i < good.len()
            implies (#[trigger] good@[i] == 32) == (i == 0 || i == 1) by {
            assert(good@[i] == seq![32u8, 32, 97][i]);
        };
        assert(good@[0] == 32 && good@[1] == 32);
        assert(bad@[0] == 32 && bad@[1] == 32 && bad@[3] == 32);
    }
    assert(pair == Some((0, 1)) && absent.is_none());
}
}
