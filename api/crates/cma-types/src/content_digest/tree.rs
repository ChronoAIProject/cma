//! Canonical ordering and value preservation, independently of Serde.

use super::order::sort_entries;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("tree_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum JsonTree<'a, T> {
    Scalar(&'a T),
    Array(Vec<JsonTree<'a, T>>),
    Object(Vec<(&'a str, JsonTree<'a, T>)>),
}

/// Rule — Canonicalize each object while preserving scalar identity, array positions and object key-value associations recursively.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_tree(input, &result), decreases input))]
pub fn canonicalize<'a, T>(input: &JsonTree<'a, T>) -> JsonTree<'a, T> {
    match input {
        JsonTree::Scalar(value) => {
            let result = JsonTree::Scalar(*value);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(canonical_tree(input, &result)); }
            result
        }
        JsonTree::Array(items) => {
            let mut output = Vec::with_capacity(items.len());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(decreases_to!(*input => *items)); }
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(invariant
                *input == JsonTree::Array(*items),
                output@.len() == index,
                index <= items@.len(),
                forall |i: int| 0 <= i < index
                    ==> canonical_tree(&(#[trigger] items@[i]), &(#[trigger] output@[i])),
                decreases_to!(*input => *items),
                decreases items@.len() - index
            ))]
            while index < items.len() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { axiom_vec_index_decreases(*items, index as int); }
                let child = canonicalize(&items[index]);
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof_decl! { let ghost previous = output@; }
                output.push(child);
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert forall |i: int| 0 <= i <= index implies
                        canonical_tree(&(#[trigger] items@[i]), &(#[trigger] output@[i])) by {
                        if i < index {
                            assert(canonical_tree(&items@[i], &previous[i]));
                        }
                    }
                }
                index += 1;
            }
            let result = JsonTree::Array(output);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(canonical_tree(input, &result)); }
            result
        }
        JsonTree::Object(items) => {
            let mut output = Vec::with_capacity(items.len());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(decreases_to!(*input => *items)); }
            let mut index = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(invariant
                *input == JsonTree::Object(*items),
                output@.len() == index,
                index <= items@.len(),
                forall |i: int| 0 <= i < index ==> object_child(items@, output@, i),
                decreases_to!(*input => *items),
                decreases items@.len() - index
            ))]
            while index < items.len() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { axiom_vec_index_decreases(*items, index as int); }
                let (key, child) = &items[index];
                let child = canonicalize(child);
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof_decl! { let ghost previous = output@; }
                output.push((*key, child));
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert forall |i: int| 0 <= i <= index implies object_child(items@, output@, i) by {
                        if i < index {
                            assert(object_child(items@, previous, i));
                        }
                    }
                }
                index += 1;
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost unsorted = output@; }
            sort_entries(output.as_mut_slice());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof_decl! { let ghost sorted = output@; }
            let result = JsonTree::Object(output);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(ordered_permutation(unsorted, sorted));
                assert forall |i: int| 0 <= i < items@.len()
                    implies items@[i].0@ == unsorted[i].0@
                        && canonical_tree(&(#[trigger] items@[i]).1, &(#[trigger] unsorted[i]).1)
                by {
                    assert(object_child(items@, unsorted, i));
                }
                assert(*input == JsonTree::Object(*items));
                match &result {
                    JsonTree::Object(after) => {
                        assert(after@ == sorted);
                        assert(exists |before_sort: Seq<(&str, JsonTree<'a, T>)>|
                            #[trigger] ordered_permutation(before_sort, after@)
                            && before_sort.len() == items@.len()
                            && forall |i: int| 0 <= i < items@.len()
                                ==> items@[i].0@ == before_sort[i].0@
                                   && canonical_tree(&(#[trigger] items@[i]).1, &(#[trigger] before_sort[i]).1));
                        reveal_with_fuel(canonical_tree, 2);
                        assert(canonical_tree(input, &result));
                    },
                    _ => assert(false),
                }
            }
            result
        }
    }
}
