use cma_types::content_digest::{
    order::{compare, first_difference, key_order, lex_less, sort_entries, symbol},
    tree::{canonical_tree, canonicalize, JsonTree},
};
use std::cmp::Ordering;
use vstd::prelude::*;
use vstd::seq_lib::to_multiset_contains;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn check_json_key_comparison(left: &[u8], right: &[u8]) {
        let result = compare(left, right);
        let prefix = compare(&[97u8], &[97u8, 0u8]);
        let unsigned = compare(&[195u8, 169u8], &[122u8]);
        let same = compare(&[32u8], &[32u8]);
        assert((result == Ordering::Equal ==> left@ == right@) // checks cmp_rule as json_key_comparison with content_digest_client::check_json_key_comparison in checks::basics::canonical_content_digest
            && (result == Ordering::Less ==> exists |i: int| 0 <= i < right@.len()
                && (i >= left@.len() || #[trigger] left@[i] < #[trigger] right@[i]))
            && prefix == Ordering::Less
            && unsigned == Ordering::Greater
            && same == Ordering::Equal
        );
    }

    pub fn check_json_entry_sort<'a>(
        arbitrary: &mut [(&'a str, u8)],
        earlier: &str,
        later: &str,
    )
        requires
            earlier.spec_bytes() == seq![97u8],
            later.spec_bytes() == seq![122u8],
    {
        let ghost original = arbitrary@;
        sort_entries(arbitrary);
        let mut entries = Vec::new();
        entries.push((later, 7u8));
        entries.push((earlier, 9u8));
        let ghost incoming = entries@;
        sort_entries(entries.as_mut_slice());
        assert(incoming[0] == (later, 7u8) && incoming[1] == (earlier, 9u8));
        assert(incoming.contains((later, 7u8)) && incoming.contains((earlier, 9u8)));
        assert(entries@.to_multiset() == incoming.to_multiset());
        proof {
            to_multiset_contains(incoming, (later, 7u8));
            to_multiset_contains(incoming, (earlier, 9u8));
            to_multiset_contains(entries@, (later, 7u8));
            to_multiset_contains(entries@, (earlier, 9u8));
        }
        assert(entries@.contains((later, 7u8)) && entries@.contains((earlier, 9u8)));
        assert(arbitrary@.len() == original.len() // checks ordered_permutation as json_entry_sort with content_digest_client::check_json_entry_sort in checks::basics::canonical_content_digest
            && arbitrary@.to_multiset() == original.to_multiset()
            && entries@.len() == 2
            && entries@[0] == (earlier, 9u8)
            && entries@[1] == (later, 7u8)
            && entries@.to_multiset() == incoming.to_multiset()
        ) by {
            let first = choose |i: int| 0 <= i < entries@.len() && entries@[i] == (earlier, 9u8);
            let second = choose |i: int| 0 <= i < entries@.len() && entries@[i] == (later, 7u8);
            if second < first {
                let a = earlier.spec_bytes();
                let z = later.spec_bytes();
                assert(a != z);
                if lex_less(z, a) {
                    let difference = choose |i: int| first_difference(z, a, i);
                    if difference == 0 {
                        assert(symbol(z, 0) > symbol(a, 0));
                    } else {
                        assert(symbol(z, difference) == symbol(a, difference));
                    }
                }
                assert(!key_order(entries@[second], entries@[first]));
            }
        }
    }

    pub fn check_json_recursive_tree(value: u8) {
        let scalar = JsonTree::Scalar(&value);
        let retained = canonicalize(&scalar);
        let first = 4u8;
        let second = 2u8;
        let mut inner = Vec::new();
        inner.push(JsonTree::Scalar(&first));
        inner.push(JsonTree::Scalar(&second));
        let mut outer = Vec::new();
        outer.push(JsonTree::Array(inner));
        let input = JsonTree::Array(outer);
        let result = canonicalize(&input);
        assert(retained == JsonTree::Scalar(&value) && match result { // checks canonical_tree as json_recursive_tree with content_digest_client::check_json_recursive_tree in checks::basics::canonical_content_digest
                JsonTree::Array(children) => children@.len() == 1 && match children@[0] {
                    JsonTree::Array(scalars) => scalars@.len() == 2
                        && scalars@[0] == JsonTree::Scalar(&first)
                        && scalars@[1] == JsonTree::Scalar(&second),
                    _ => false,
                },
                _ => false,
            }
        ) by {
            reveal_with_fuel(canonical_tree, 4);
        }
    }
}
