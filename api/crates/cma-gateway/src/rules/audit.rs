#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("audit_spec.rs");

// Rule — Audit custody and replay require the same optional field, down to the supplied text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_audit_field(observed, expected)))]
pub fn field_matches(observed: Option<&str>, expected: Option<&str>) -> bool {
    match (observed, expected) {
        (Some(observed), Some(expected)) => observed == expected,
        (None, None) => true,
        _ => false,
    }
}

// Rule — A replay retains every expected field, in its original position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_replay_fields(observed@, expected@, result)))]
pub fn replay_fields_match(observed: &[Option<&str>], expected: &[Option<&str>]) -> bool {
    if observed.len() != expected.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected.len(), observed.len() == expected.len(),
            forall |i: int| 0 <= i < index ==> same_audit_field(observed@[i], expected@[i]),
        decreases expected.len() - index
    ))]
    while index < expected.len() {
        if !field_matches(observed[index], expected[index]) {
            return false;
        }
        index += 1;
    }
    true
}
