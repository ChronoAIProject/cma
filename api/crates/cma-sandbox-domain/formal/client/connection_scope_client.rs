use cma_sandbox_domain::connection_scope::{connection_byte, connection_value_is_valid};
use vstd::prelude::*;

verus! {

pub fn check_connection_scope() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let services: &[&str] = &["a"];
    let exact: &[u8] = &[b'Z', b'a', b'9', b'-', b'_'];
    let malformed: &[u8] = &[b'A', b'.'];
    assert forall |i: int| 0 <= i < exact@.len() implies connection_byte(exact@[i]) by {
        assert(0 <= i <= 4);
    }
    assert(!connection_byte(malformed@[1]));
    let accepted = connection_value_is_valid(exact, Some(("a", services)));
    let foreign = connection_value_is_valid(exact, Some(("b", services)));
    let rejected = connection_value_is_valid(malformed, Some(("a", services)));
    let empty = connection_value_is_valid(&[], None);
    assert(accepted && !foreign && !rejected && !empty); // checks connection_scope_rule with connection_scope_client::check_connection_scope in connection_scope_cases::connection_names_and_membership_preserve_the_existing_scope
    let unscoped = connection_value_is_valid(exact, None);
    assert(unscoped);
}

}
