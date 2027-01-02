//! Whole retained directory normalization shared by Revive and Image update.

use std::cmp::Ordering;

use crate::rules::tombstone_valid;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("tombstone_rules_spec.rs");

/// Original Home, absolute path and incarnation, in that order.
pub type Tombstone<'a> = (&'a str, &'a str, &'a str);

// Rule — The first unequal byte decides, with a proper prefix before its extension.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures directory_byte_order_rule(left@, right@, result),
))]
pub fn compare_directory_bytes(left: &[u8], right: &[u8]) -> Ordering {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= left.len(), index <= right.len(),
        forall |i: int| 0 <= i < index ==> #[trigger] left@[i] == #[trigger] right@[i],
        decreases left.len() - index,
    ))]
    while index < left.len() && index < right.len() {
        if left[index] < right[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(directory_difference(left@, right@, index as int)); }
            return Ordering::Less;
        }
        if left[index] > right[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(directory_difference(right@, left@, index as int)); }
            return Ordering::Greater;
        }
        index += 1;
    }
    if left.len() < right.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(directory_difference(left@, right@, index as int)); }
        Ordering::Less
    } else if left.len() > right.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(directory_difference(right@, left@, index as int)); }
        Ordering::Greater
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(left@ =~= right@); }
        Ordering::Equal
    }
}

// Rule — Validate every original row, then keep one copy of each exact directory
// in path order, breaking ties by incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures normalize_tombstones_rule(home, entries@, result),
))]
pub fn normalize_tombstones<'a>(
    home: &str,
    mut entries: Vec<Tombstone<'a>>,
) -> Option<Vec<Tombstone<'a>>> {
    #[cfg(verus_keep_ghost)]
    proof_decl! { let ghost input = entries@; }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        entries@ == input, index <= entries.len(),
        forall |i: int| 0 <= i < index ==> admitted_tombstone(home, #[trigger] entries@[i]),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        let row = entries[index];
        if !tombstone_valid(row.0, home, row.2, row.1.as_bytes()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!admitted_tombstone(home, entries@[index as int]));
            }
            return None;
        }
        index += 1;
    }

    let (compare,) = (
        #[cfg_attr(verus_keep_ghost, verus_spec(result: Ordering =>
            ensures directory_order(*left, *right, result),
        ))]
        |left: &Tombstone<'a>, right: &Tombstone<'a>| {
            match compare_directory_bytes(left.1.as_bytes(), right.1.as_bytes()) {
                Ordering::Equal => compare_directory_bytes(left.2.as_bytes(), right.2.as_bytes()),
                order => order,
            }
        },
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        prove_total_order(compare, entries@);
    }
    entries.sort_by(compare);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        prove_sorted(compare, input, entries@, home);
    }

    let mut unique = Vec::with_capacity(entries.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= entries.len(), unique.len() <= index,
        forall |i: int| 0 <= i < input.len() ==> admitted_tombstone(home, #[trigger] input[i]),
        forall |i: int| 0 <= i < entries.len() ==> admitted_tombstone(home, #[trigger] entries@[i]),
        forall |i: int, j: int| 0 <= i < j < entries.len() ==>
            #[trigger] directory_nondecreasing(entries@[i], entries@[j]),
        forall |i: int, j: int| 0 <= i < j < unique.len() ==>
            #[trigger] tombstone_before(unique@[i], unique@[j]),
        forall |i: int| 0 <= i < unique.len() ==> input.contains(#[trigger] unique@[i]),
        forall |i: int| 0 <= i < unique.len() ==> entries@.subrange(0, index as int).contains(#[trigger] unique@[i]),
        forall |i: int| 0 <= i < index ==> #[trigger] preserves_directory(unique@, entries@[i]),
        index > 0 ==> unique.len() > 0 && same_directory(entries@[index as int - 1], unique@.last()),
        entries@.to_multiset() == input.to_multiset(),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        let row = entries[index];
        let distinct = index == 0
            || row.1 != entries[index - 1].1
            || row.2 != entries[index - 1].2;
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost prior = unique@; }
        if distinct {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if index > 0 {
                    let previous = entries@[index as int - 1];
                    vstd::utf8::encode_utf8_decode_utf8(previous.1@);
                    vstd::utf8::encode_utf8_decode_utf8(previous.2@);
                    vstd::utf8::encode_utf8_decode_utf8(row.1@);
                    vstd::utf8::encode_utf8_decode_utf8(row.2@);
                    assert(!same_directory(previous, row));
                }
                prove_next(input, entries@, unique@, index as int, home);
            }
            unique.push(row);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            if !distinct {
                assert(index > 0);
                assert(row.1@ == entries@[index as int - 1].1@);
                assert(row.2@ == entries@[index as int - 1].2@);
            }
            prove_presence(entries@, prior, unique@, index as int, distinct, home);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |i: int| 0 <= i < input.len() implies
            #[trigger] preserves_directory(unique@, input[i]) by {
            vstd::seq_lib::to_multiset_contains(input, input[i]);
            vstd::seq_lib::to_multiset_contains(entries@, input[i]);
            let k = choose |k: int| 0 <= k < entries.len() && entries@[k] == input[i];
            assert(preserves_directory(unique@, entries@[k]));
        }
    }
    Some(unique)
}
