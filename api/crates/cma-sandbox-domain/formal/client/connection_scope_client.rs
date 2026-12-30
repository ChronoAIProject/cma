use cma_sandbox_domain::connection_scope::{
    connection_byte, connection_matches_scope, connection_text_is_valid,
};
use vstd::prelude::*;

verus! {

pub fn check_connection_text() {
    let exact: &[u8] = &[b'Z', b'a', b'9', b'-', b'_'];
    let malformed: &[u8] = &[b'A', b'.'];
    assert forall |i: int| 0 <= i < exact@.len() implies connection_byte(exact@[i]) by {
        assert(0 <= i <= 4);
    }
    let accepted = connection_text_is_valid(exact);
    let rejected = connection_text_is_valid(malformed);
    let empty = connection_text_is_valid(&[]);
    assert(accepted && !rejected && !empty); // checks connection_text_rule with connection_scope_client::check_connection_text in connection_scope_cases::connection_names_and_membership_preserve_the_existing_scope
}

pub fn check_connection_scope() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let services: &[&str] = &["a"];
    let exact: &[u8] = &[b'A'];
    let invalid: &[u8] = &[b'.'];
    let accepted = connection_matches_scope("a", exact, services);
    let foreign = connection_matches_scope("b", exact, services);
    let malformed = connection_matches_scope("a", invalid, services);
    assert(accepted && !foreign && !malformed); // checks connection_scope_rule with connection_scope_client::check_connection_scope in connection_scope_cases::connection_names_and_membership_preserve_the_existing_scope
}

}
