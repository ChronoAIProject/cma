use cma_sandbox_domain::connection_scope::{
    allowed_name, connection_byte, connection_matches_scope,
};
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
    assert(allowed_name(exact@));
    assert(!allowed_name(malformed@)) by {
        if allowed_name(malformed@) {
            assert(connection_byte(malformed@[1]));
            assert(!connection_byte(malformed@[1]));
        }
    }
    assert(exists |i: int| 0 <= i < services@.len() && services@[i]@ == "a"@) by {
        assert(services@[0]@ == "a"@);
    }
    assert(!exists |i: int| 0 <= i < services@.len() && services@[i]@ == "b"@) by {
        if exists |i: int| 0 <= i < services@.len() && services@[i]@ == "b"@ {
            let i = choose |i: int| 0 <= i < services@.len() && services@[i]@ == "b"@;
            assert(i == 0);
            assert("a"@ != "b"@);
        }
    }
    let accepted = connection_matches_scope("a", exact, services);
    let foreign = connection_matches_scope("b", exact, services);
    let rejected = connection_matches_scope("a", malformed, services);
    let empty = connection_matches_scope("a", &[], services);
    assert(accepted && !foreign && !rejected && !empty); // checks connection_scope_rule with connection_scope_client::check_connection_scope in connection_scope_cases::connection_names_and_membership_preserve_the_existing_scope
}

}
