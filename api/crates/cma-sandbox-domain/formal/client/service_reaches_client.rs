use std::cmp::Ordering;

use cma_sandbox_domain::credential::service_reaches::{
    append_service_names, canonical_service_names, compare_service_bytes, copy_scope_service_ids,
    own_service_ids, resolve_service_reaches, sort_service_names, unique_sorted_service_names,
};
use cma_sandbox_domain::credential::service_reaches::{has_value, initial_or_granted, service_has_value};
use cma_sandbox_domain::credential::SandboxServiceGrant;
use cma_types::{ServiceId, SubjectId};
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_service_byte_order() {
    let left = &"one";
    let right = &"one-more";
    proof {
        reveal_strlit("one");
        reveal_strlit("one-more");
        vstd::string::is_ascii_spec_bytes("one");
        vstd::string::is_ascii_spec_bytes("one-more");
    }
    let forward = compare_service_bytes(left, right);
    let reverse = compare_service_bytes(right, left);
    let equal = compare_service_bytes(left, left);
    assert(forward is Less && reverse is Greater && equal is Equal); // checks service_byte_order_rule with service_reaches_client::check_service_byte_order in service_access_successor::effective_service_reaches_preserve_scope_precedence_and_legacy_order
}

pub fn check_sort_preserves_membership() {
    let mut names = vec!["b", "a", "b"];
    let ghost original = names@;
    sort_service_names(&mut names);
    assert(names@.to_multiset() == original.to_multiset()); // checks service_name_sort_rule with service_reaches_client::check_sort_preserves_membership in service_access_successor::effective_service_reaches_preserve_scope_precedence_and_legacy_order
}

pub fn check_dedup_preserves_membership() {
    let repeated: [&str; 2] = ["a", "a"];
    let result = unique_sorted_service_names(&repeated);
    proof {
        assert(encode_utf8(repeated@[0]@) == encode_utf8("a"@));
        assert(has_value(repeated@, encode_utf8("a"@)));
    }
    assert(exists|i: int| 0 <= i < result@.len() && encode_utf8((#[trigger] result@[i])@) == encode_utf8("a"@)) by { // checks unique_service_name_rule with service_reaches_client::check_dedup_preserves_membership in service_access_successor::effective_service_reaches_preserve_scope_precedence_and_legacy_order
        let ghost_query = encode_utf8("a"@);
        assert(has_value(result@, ghost_query) ==> (exists|i: int| 0 <= i < result@.len() && #[trigger] encode_utf8(result@[i]@) == ghost_query));
    }
}

pub fn check_union_keeps_services() {
    let input = vec!["b", "a", "b"];
    let ghost supplied = input@;
    let result = canonical_service_names(input);
    proof {
        assert(encode_utf8(supplied[0]@) == encode_utf8("b"@));
        assert(has_value(supplied, encode_utf8("b"@)));
    }
    assert(exists|i: int| 0 <= i < result@.len() && encode_utf8((#[trigger] result@[i])@) == encode_utf8("b"@)) by { // checks service_name_union_rule with service_reaches_client::check_union_keeps_services in service_access_successor::effective_service_reaches_preserve_scope_precedence_and_legacy_order
        let ghost_query = encode_utf8("b"@);
        assert(has_value(result@, ghost_query) ==> (exists|i: int| 0 <= i < result@.len() && #[trigger] encode_utf8(result@[i]@) == ghost_query));
    }
}

pub fn check_projected_service_names() {
    let mut names = vec!["initial"];
    let additions = vec![ServiceId("granted".to_owned())];
    append_service_names(&mut names, additions.as_slice());
    assert(names@.len() == 2 && names@[0]@ == "initial"@ && names@[1]@ == "granted"@); // checks names_appended with service_reaches_client::check_projected_service_names in service_access_successor::effective_service_reaches_preserve_scope_precedence_and_legacy_order
}

pub fn check_owned_service_ids() {
    let names: [&str; 2] = ["b", "a"];
    let result = own_service_ids(&names);
    assert(result@.len() == 2 && result@[0].0@ == "b"@ && result@[1].0@ == "a"@); // checks owned_names_match with service_reaches_client::check_owned_service_ids in service_access_successor::effective_service_reaches_preserve_scope_precedence_and_legacy_order
}

pub fn check_scope_copy() {
    let scope = vec![ServiceId("b".to_owned()), ServiceId("a".to_owned()), ServiceId("b".to_owned())];
    let result = copy_scope_service_ids(scope.as_slice());
    assert(result@.len() == 3 && result@[0].0@ == "b"@ && result@[1].0@ == "a"@ && result@[2].0@ == "b"@); // checks same_service_sequence with service_reaches_client::check_scope_copy in service_access_successor::effective_service_reaches_preserve_scope_precedence_and_legacy_order
}

pub fn check_service_reaches() {
    let creation = vec![ServiceId("creation".to_owned())];
    let grant = SandboxServiceGrant {
        services: vec![ServiceId("granted".to_owned())],
        authorized_by: SubjectId("owner".to_owned()),
        authorized_at: "time".to_owned(),
        credential_generation_floor: 1,
    };
    let grants = vec![grant];
    let empty = Vec::<ServiceId>::new();
    let explicit = resolve_service_reaches(Some(empty.as_slice()), creation.as_slice(), grants.as_slice());
    let legacy = resolve_service_reaches(None, creation.as_slice(), grants.as_slice());
    assert(explicit@.len() == 0); // checks exact_reaches with service_reaches_client::check_service_reaches in service_access_successor::effective_service_reaches_preserve_scope_precedence_and_legacy_order
    proof {
        assert(encode_utf8(grants@[0].services@[0].0@) == encode_utf8("granted"@));
        assert(initial_or_granted(creation@, grants@, grants@.len() as int, encode_utf8("granted"@)));
        assert(service_has_value(legacy@, encode_utf8("granted"@)));
    }
    assert(exists|i: int| 0 <= i < legacy@.len() && #[trigger] encode_utf8(legacy@[i].0@) == encode_utf8("granted"@));
}

} // verus!
