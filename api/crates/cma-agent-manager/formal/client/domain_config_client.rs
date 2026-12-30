use cma_agent_manager::{
    legal_terms_separators, legal_terms_setting, replica_origin_valid, task_experience_source,
    OriginParts, TaskExperienceSource,
};
use vstd::prelude::*;

verus! {

pub fn check_legal_terms_setting(raw: Option<&str>) {
    let chosen = legal_terms_setting(raw);
    let missing = legal_terms_setting(None);
    let empty = legal_terms_setting(Some(""));
    let whitespace = legal_terms_setting(Some(" "));
    let ghost present = raw is Some && raw->0.len() > 0;
    assert((chosen is Some) == present && (present ==> chosen->0@ == raw->0@)); // checks legal_terms_setting_rule as legal_terms_setting_rule with domain_config_client::check_legal_terms_setting in domain_config_boundary::legal_terms_keep_field_order_and_error_precedence
    proof {
        reveal_strlit("");
        reveal_strlit(" ");
        assert(vstd::utf8::is_ascii_chars(""@));
        assert(vstd::utf8::is_ascii_chars(" "@));
        vstd::utf8::is_ascii_chars_encode_utf8(""@);
        vstd::utf8::is_ascii_chars_encode_utf8(" "@);
        assert(vstd::utf8::encode_utf8(""@).len() == 0);
        assert(vstd::utf8::encode_utf8(" "@).len() == 1);
    }
    assert(missing.is_none());
    assert(empty.is_none());
    assert(whitespace is Some && whitespace->0@ == " "@);
}

pub fn check_task_experience_source(raw: Option<&str>) {
    let selected = task_experience_source(raw);
    let ghost observed = selected;
    let absent = task_experience_source(None);
    let blank = task_experience_source(Some(""));
    let ghost exact = match observed {
        TaskExperienceSource::Default => raw.is_none(),
        TaskExperienceSource::Configured { contents } => raw is Some && contents@ == raw->0@,
    };
    assert(exact); // checks task_experience_source_rule as task_experience_source_rule with domain_config_client::check_task_experience_source in domain_config_boundary::task_experience_stays_off_without_an_explicit_policy
    assert(absent is Default && blank is Configured);
}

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
}

pub fn check_legal_terms_two_spaces() {
    let good: &[u8] = &[32, 32];
    let pair = legal_terms_separators(good);
    proof {
        assert(good@ =~= seq![32u8, 32]);
    }
    assert(pair == Some((0, 1)));
}

pub fn check_legal_terms_three_spaces() {
    let bad: &[u8] = &[32, 32, 32];
    let absent = legal_terms_separators(bad);
    assert(absent.is_none());
}
}
