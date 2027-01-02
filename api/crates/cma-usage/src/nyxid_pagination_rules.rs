//! Admit one continuation and compare the portions carried on every cursor page.

use crate::allocated_transport_rules::Cursor;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("nyxid_pagination_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures nyxid_continuation_rule(seen@, next, admitted)))]
pub fn nyxid_continuation(seen: &[String], next: &str) -> bool {
    if seen.len() >= 8 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= seen.len(), seen.len() < 8,
            forall |i: int| 0 <= i < index ==> #[trigger] seen@[i]@ != next@,
        decreases seen.len() - index
    ))]
    while index < seen.len() {
        if seen[index].as_str() == next {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(seen@[index as int]@ == next@);
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures nyxid_page_matches_rule(first, next, same)))]
pub fn nyxid_page_matches(first: &Cursor, next: &Cursor) -> bool {
    let head = match (&first.head_digest, &next.head_digest) {
        (Some(first), Some(next)) => first.as_str() == next.as_str(),
        (None, None) => true,
        _ => false,
    };
    let validated_head = match (&first.validated_head_digest, &next.validated_head_digest) {
        (Some(first), Some(next)) => first.as_str() == next.as_str(),
        (None, None) => true,
        _ => false,
    };
    first.contiguous_sequence.as_str() == next.contiguous_sequence.as_str()
        && first.validated_sequence.as_str() == next.validated_sequence.as_str()
        && first.highest_sequence.as_str() == next.highest_sequence.as_str()
        && head && validated_head
}
