use cma_agent_manager::{
    access_migration_bounds, access_wildcard_is_lone, all_access_agent_ids_valid, canonical_https_origin_valid,
    contains_access_value, has_byte_prefix, http_origin_valid, mongodb_scheme_valid, starts_with_bytes,
    retained_origin_count_allowed, valid_access_agent_id, OriginParts,
};
use vstd::prelude::*;

verus! {

pub fn check_http(parts: &OriginParts<'_>) {
    let accepted = http_origin_valid(parts);
    let mut example = OriginParts {
        scheme: "http", path: "/", host_present: true, username_empty: true,
        password_present: false, query_present: false, fragment_present: false,
    };
    let clean = http_origin_valid(&example);
    example.query_present = true;
    let queried = http_origin_valid(&example);
    assert(accepted == ( (parts.scheme@ == "https"@ || parts.scheme@ == "http"@) && parts.host_present && parts.username_empty && !parts.password_present && !parts.query_present && !parts.fragment_present && (parts.path@.len() == 0 || parts.path@ == "/"@) )); // checks http_origin_rule as http_origin_rule with access_client::check_http in access_boundary::origin_and_mongodb_boundaries
    assert(clean && !queried);
}

pub fn check_https(parts: &OriginParts<'_>, raw: &str, serialized: &str) {
    let accepted = canonical_https_origin_valid(parts, raw, serialized);
    let example = OriginParts {
        scheme: "https", path: "/", host_present: true, username_empty: true,
        password_present: false, query_present: false, fragment_present: false,
    };
    let clean = canonical_https_origin_valid(&example, "", "");
    let altered = canonical_https_origin_valid(&example, "https://a.example/", "https://a.example");
    proof { reveal_strlit(""); reveal_strlit("https://a.example"); reveal_strlit("https://a.example/"); }
    assert(accepted == ( raw.len() <= 2048 && raw@ == serialized@ && parts.scheme@ == "https"@ && parts.path@ == "/"@ && parts.host_present && parts.username_empty && !parts.password_present && !parts.query_present && !parts.fragment_present )); // checks canonical_https_origin_rule as canonical_https_origin_rule with access_client::check_https in access_boundary::origin_and_mongodb_boundaries
    assert(clean && !altered);
}

pub fn check_prefix(bytes: &[u8], prefix: &[u8]) {
    let matches = has_byte_prefix(bytes, prefix);
    let good = has_byte_prefix(&[109, 111, 110], &[109, 111]);
    let bad = has_byte_prefix(&[109, 111, 110], &[109, 112]);
    assert(matches == (prefix.len() <= bytes.len() && forall|i: int| 0 <= i < prefix.len() ==> #[trigger] bytes@[i] == prefix@[i] )); // checks byte_prefix_rule as byte_prefix_rule with access_client::check_prefix in access_boundary::origin_and_mongodb_boundaries
    assert(good && !bad);
}

pub fn check_mongodb(uri: &[u8]) {
    let valid = mongodb_scheme_valid(uri);
    let standard: &[u8] = &[109, 111, 110, 103, 111, 100, 98, 58, 47, 47];
    let srv: &[u8] = &[109, 111, 110, 103, 111, 100, 98, 43, 115, 114, 118, 58, 47, 47];
    let standard_scheme = mongodb_scheme_valid(standard);
    let srv_scheme = mongodb_scheme_valid(srv);
    let missing = mongodb_scheme_valid(&[104, 116, 116, 112, 58, 47, 47]);
    proof {
        assert(standard@ =~= seq![109u8, 111, 110, 103, 111, 100, 98, 58, 47, 47]);
        assert(srv@ =~= seq![109u8, 111, 110, 103, 111, 100, 98, 43, 115, 114, 118, 58, 47, 47]);
        assert forall|i: int| 0 <= i < standard.len() implies
            #[trigger] standard@[i] == seq![109u8, 111, 110, 103, 111, 100, 98, 58, 47, 47][i] by {};
        assert forall|i: int| 0 <= i < srv.len() implies
            #[trigger] srv@[i] == seq![109u8, 111, 110, 103, 111, 100, 98, 43, 115, 114, 118, 58, 47, 47][i] by {};
    }
    assert(valid == (starts_with_bytes(uri@, standard@) || starts_with_bytes(uri@, srv@))); // checks mongodb_scheme_rule as mongodb_scheme_rule with access_client::check_mongodb in access_boundary::origin_and_mongodb_boundaries
    assert(standard_scheme && srv_scheme && !missing);
}

pub fn check_retained_count(count: usize) {
    let allowed = retained_origin_count_allowed(count);
    let fourth = retained_origin_count_allowed(4);
    let fifth = retained_origin_count_allowed(5);
    assert(allowed == (count <= 4)); // checks retained_origin_count_rule as retained_origin_count_rule with access_client::check_retained_count in access_boundary::retained_access_boundaries
    assert(fourth && !fifth);
}

pub fn check_contains(values: &[String], key: &str, wildcard: bool) {
    let found = contains_access_value(values, key, wildcard);
    let empty = contains_access_value(&[], "agt_example", true);
    let wildcard_entry = ["*".to_owned()];
    let matched = contains_access_value(&wildcard_entry, "agt_example", true);
    let literal = contains_access_value(&wildcard_entry, "agt_example", false);
    proof { reveal_strlit("*"); reveal_strlit("agt_example"); }
    assert(found == (exists|i: int| 0 <= i < values.len() && ((#[trigger] values@[i])@ == key@ || (wildcard && values@[i]@ == "*"@)) )); // checks access_value_rule as access_value_rule with access_client::check_contains in access_boundary::retained_access_boundaries
    assert(!empty && matched && !literal);
}

pub fn check_scope(revision: u64, count: usize) {
    let allowed = access_migration_bounds(revision, count);
    let minimum = access_migration_bounds(2, 1);
    let maximum = access_migration_bounds(9_223_372_036_854_775_807, 64);
    let too_many = access_migration_bounds(2, 65);
    let too_old = access_migration_bounds(1, 1);
    assert(allowed == (2 <= revision <= 9_223_372_036_854_775_807 && 1 <= count <= 64)); // checks access_migration_bounds_rule as access_migration_bounds_rule with access_client::check_scope in access_boundary::retained_access_boundaries
    assert(minimum && maximum && !too_many && !too_old);
}

pub fn check_wildcard(values: &[String]) {
    let all = access_wildcard_is_lone(values);
    let wildcard = ["*".to_owned()];
    let other = ["".to_owned()];
    let mixed_values = ["*".to_owned(), "".to_owned()];
    let lone = access_wildcard_is_lone(&wildcard);
    let ordinary = access_wildcard_is_lone(&other);
    let mixed = access_wildcard_is_lone(&mixed_values);
    proof { reveal_strlit("*"); reveal_strlit(""); }
    assert(all == (values.len() == 1 && values@[0]@ == "*"@)); // checks access_wildcard_rule as access_wildcard_rule with access_client::check_wildcard in access_boundary::retained_access_boundaries
    assert(lone && !ordinary && !mixed);
}

pub fn check_agent_id(id: &[u8]) {
    let valid = valid_access_agent_id(id);
    let bytes: &[u8] = &[97, 103, 116, 95, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 97, 98, 99, 100,
        101, 102, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 97, 98, 99, 100, 101, 102];
    let lower = valid_access_agent_id(bytes);
    let missing = valid_access_agent_id(&[97, 103, 116, 95]);
    proof {
        assert forall|i: int| 4 <= i < 36 implies
            48 <= #[trigger] bytes@[i] <= 57 || 97 <= bytes@[i] <= 102
        by {
            assert(bytes@[i] == seq![97u8, 103, 116, 95, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57,
                97, 98, 99, 100, 101, 102, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57,
                97, 98, 99, 100, 101, 102][i]);
        }
    }
    assert(valid == (id.len() == 36 && id@[0] == 97 && id@[1] == 103 && id@[2] == 116 && id@[3] == 95 && forall|i: int| 4 <= i < id.len() ==> 48 <= #[trigger] id@[i] <= 57 || 97 <= id@[i] <= 102 )); // checks access_agent_id_rule as access_agent_id_rule with access_client::check_agent_id in access_boundary::retained_access_boundaries
    assert(lower && !missing);
}

pub fn check_agent_ids(values: &[String]) {
    let valid = all_access_agent_ids_valid(values);
    let empty = all_access_agent_ids_valid(&[]);
    let malformed = ["*".to_owned()];
    let wildcard = all_access_agent_ids_valid(&malformed);
    let ghost every_id_is_canonical = forall|i: int| 0 <= i < values.len() ==> {
        let bytes = vstd::utf8::encode_utf8((#[trigger] values@[i])@);
        bytes.len() == 36
            && bytes[0] == 97 && bytes[1] == 103 && bytes[2] == 116 && bytes[3] == 95
            && (forall|j: int| 4 <= j < 36
                ==> 48 <= #[trigger] bytes[j] <= 57 || 97 <= bytes[j] <= 102)
    };
    assert(valid == every_id_is_canonical); // checks access_agent_ids_rule as access_agent_ids_rule with access_client::check_agent_ids in access_boundary::retained_access_boundaries
    proof {
        reveal_strlit("*");
        assert(malformed@[0]@ == "*"@);
        assert("*"@ =~= seq!['*']);
        assert(vstd::utf8::is_ascii_chars("*"@));
        vstd::utf8::is_ascii_chars_encode_utf8("*"@);
        assert(vstd::utf8::encode_utf8(malformed@[0]@).len() == 1);
    }
    assert(empty && !wildcard);
}

}
