use cma_types::ServiceId;
use core::cmp::Ordering;

use super::SandboxServiceGrant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_reaches_spec.rs");

/// Order service names by their UTF-8 bytes, with a proper prefix first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_byte_order_rule(vstd::utf8::encode_utf8(left_name@), vstd::utf8::encode_utf8(right_name@), result)))]
pub fn compare_service_bytes(left_name: &&str, right_name: &&str) -> Ordering {
    let left = left_name.as_bytes();
    let right = right_name.as_bytes();
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= left.len(), i <= right.len(),
            left@ == vstd::utf8::encode_utf8(left_name@), right@ == vstd::utf8::encode_utf8(right_name@),
            forall|j: int| 0 <= j < i ==> left@[j] == #[trigger] right@[j],
        decreases left.len() - i,
    ))]
    while i < left.len() && i < right.len() {
        if left[i] < right[i] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {assert(first_smaller(left@, right@, i as int));}
            return Ordering::Less;
        }
        if left[i] > right[i] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {assert(first_smaller(right@, left@, i as int));}
            return Ordering::Greater;
        }
        i += 1;
    }
    if left.len() < right.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {assert(i == left.len());}
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|j: int| 0 <= j < i implies byte_or_end(left@, j) == #[trigger] right@[j] by {
                assert(left@[j] == right@[j]);
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {assert(first_smaller(left@, right@, i as int));}
        Ordering::Less
    } else if right.len() < left.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {assert(i == right.len());}
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|j: int| 0 <= j < i implies byte_or_end(right@, j) == #[trigger] left@[j] by {
                assert(left@[j] == right@[j]);
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {assert(first_smaller(right@, left@, i as int));}
        Ordering::Greater
    } else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {assert(left@ =~= right@);}
        Ordering::Equal
    }
}

/// Order the borrowed names using the same comparison as the legacy set.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures service_name_sort_rule(old(values)@, final(values)@)))]
pub fn sort_service_names(values: &mut Vec<&str>) {
    let comparator = compare_service_bytes;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {let ghost input = values@;}
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn transitive(left: Seq<u8>, middle: Seq<u8>, right: Seq<u8>)
            requires before(left, middle), before(middle, right),
            ensures before(left, right),
        {
            let a = choose|i: int| #[trigger] first_smaller(left, middle, i);
            let b = choose|i: int| #[trigger] first_smaller(middle, right, i);
            let first = if a < b { a } else { b };
            assert forall|j: int| 0 <= j < first implies byte_or_end(left, j) == #[trigger] right[j] by {
                assert(middle[j] == right[j]);
            }
            if a < b {
                assert(middle[a] == right[a]);
            } else if a == b {
                assert(byte_or_end(left, a) < middle[a] < right[a]);
            } else {
                assert(byte_or_end(left, b) == middle[b]);
            }
            assert(first_smaller(left, right, first));
        }

        proof fn asymmetric(left: Seq<u8>, right: Seq<u8>)
            ensures before(left, right) ==> !before(right, left),
        {
            if before(left, right) && before(right, left) {
                transitive(left, right, left);
                assert(!before(left, left));
            }
        }

        proof fn order_is_unique(left: Seq<u8>, right: Seq<u8>, a: Ordering, b: Ordering)
            requires service_byte_order_rule(left, right, a), service_byte_order_rule(left, right, b),
            ensures a == b,
        {
            asymmetric(left, right);
            assert(!before(left, left));
            assert(!before(right, right));
        }

        assert forall |i: int, j: int, first: Ordering, reverse: Ordering|
            0 <= i < input.len() && 0 <= j < input.len()
                && #[trigger] call_ensures(comparator, (&input[i], &input[j]), first)
                && #[trigger] call_ensures(comparator, (&input[j], &input[i]), reverse)
                implies reverse == match first {
                    Ordering::Less => Ordering::Greater, Ordering::Equal => Ordering::Equal,
                    Ordering::Greater => Ordering::Less,
                } by {
            let opposite = match first {
                Ordering::Less => Ordering::Greater, Ordering::Equal => Ordering::Equal,
                Ordering::Greater => Ordering::Less,
            };
            order_is_unique(vstd::utf8::encode_utf8(input[j]@), vstd::utf8::encode_utf8(input[i]@), reverse, opposite);
        }
        assert forall |i: int, j: int, first: Ordering, second: Ordering|
            0 <= i < input.len() && 0 <= j < input.len()
                && #[trigger] call_ensures(comparator, (&input[i], &input[j]), first)
                && #[trigger] call_ensures(comparator, (&input[i], &input[j]), second)
                implies first == second by {
            order_is_unique(vstd::utf8::encode_utf8(input[i]@), vstd::utf8::encode_utf8(input[j]@), first, second);
        }
        assert forall |i: int, j: int, k: int, first: Ordering, second: Ordering, third: Ordering|
            0 <= i < input.len() && 0 <= j < input.len() && 0 <= k < input.len()
                && #[trigger] call_ensures(comparator, (&input[i], &input[j]), first)
                && #[trigger] call_ensures(comparator, (&input[j], &input[k]), second)
                && #[trigger] call_ensures(comparator, (&input[i], &input[k]), third)
                && first != Ordering::Greater && second != Ordering::Greater
                implies third != Ordering::Greater
                    && (first == Ordering::Less || second == Ordering::Less ==> third == Ordering::Less) by {
            if first == Ordering::Less && second == Ordering::Less {
                transitive(vstd::utf8::encode_utf8(input[i]@), vstd::utf8::encode_utf8(input[j]@), vstd::utf8::encode_utf8(input[k]@));
            }
            let expected = if first == Ordering::Less || second == Ordering::Less {
                Ordering::Less
            } else {
                Ordering::Equal
            };
            order_is_unique(vstd::utf8::encode_utf8(input[i]@), vstd::utf8::encode_utf8(input[k]@), third, expected);
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |a: &str, b: &str| #[trigger] before(vstd::utf8::encode_utf8(b@), vstd::utf8::encode_utf8(a@)) implies
            call_ensures(comparator, (&a, &b), Ordering::Greater) by {
        }
    }
    values.as_mut_slice().sort_unstable_by(comparator);
}

/// Keep the first occurrence of each name in an already ordered list.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires sorted(values@), ensures unique_service_name_rule(values@, result@)))]
pub fn unique_sorted_service_names<'a>(values: &[&'a str]) -> Vec<&'a str> {
    let mut result: Vec<&str> = Vec::new();
    let mut i = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {let ghost input = values@;}
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= values.len(), input == values@, sorted(input),
            strictly_sorted(result@),
            result@.len() <= i,
            i == 0 <==> result@.len() == 0,
            i > 0 ==> vstd::utf8::encode_utf8(result@.last()@) == vstd::utf8::encode_utf8(input[i - 1]@),
            forall|b: Seq<u8>| #[trigger] has_value(result@, b) <==>
                exists|j: int| 0 <= j < i && #[trigger] vstd::utf8::encode_utf8(input[j]@) == b,
        decreases values.len() - i,
    ))]
    while i < values.len() {
        let value = values[i];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {let ghost prefix = result@;}
        let append = i == 0 || value != values[i - 1];
        if append {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn transitive(left: Seq<u8>, middle: Seq<u8>, right: Seq<u8>)
                    requires before(left, middle), before(middle, right),
                    ensures before(left, right),
                {
                    let a = choose|i: int| #[trigger] first_smaller(left, middle, i);
                    let b = choose|i: int| #[trigger] first_smaller(middle, right, i);
                    let first = if a < b { a } else { b };
                    assert forall|j: int| 0 <= j < first implies byte_or_end(left, j) == #[trigger] right[j] by {
                        assert(middle[j] == right[j]);
                    }
                    if a < b {
                        assert(middle[a] == right[a]);
                    } else if a == b {
                        assert(byte_or_end(left, a) < middle[a] < right[a]);
                    } else {
                        assert(byte_or_end(left, b) == middle[b]);
                    }
                    assert(first_smaller(left, right, first));
                }

                proof fn earliest_difference(left: Seq<u8>, right: Seq<u8>, mismatch: int) -> (first: int)
                    requires 0 <= mismatch < left.len(), mismatch < right.len(), left[mismatch] != right[mismatch],
                    ensures
                        0 <= first <= mismatch,
                        left[first] != right[first],
                        forall|j: int| 0 <= j < first ==> left[j] == #[trigger] right[j],
                    decreases mismatch,
                {
                    if exists|j: int| 0 <= j < mismatch && left[j] != #[trigger] right[j] {
                        let earlier = choose|j: int| 0 <= j < mismatch && left[j] != #[trigger] right[j];
                        earliest_difference(left, right, earlier)
                    } else {
                        mismatch
                    }
                }

                proof fn compare_result_lemma(left: Seq<u8>, right: Seq<u8>)
                    ensures left != right ==> before(left, right) || before(right, left),
                {
                    if left != right {
                        let n = if left.len() < right.len() { left.len() } else { right.len() };
                        if exists|i: int| 0 <= i < n && left[i] != #[trigger] right[i] {
                            let mismatch = choose|i: int| 0 <= i < n && left[i] != #[trigger] right[i];
                            let i = earliest_difference(left, right, mismatch);
                            assert forall|j: int| 0 <= j < i implies left[j] == #[trigger] right[j] by {}
                            if left[i] < right[i] {
                                assert(first_smaller(left, right, i));
                            } else {
                                assert(first_smaller(right, left, i));
                            }
                        } else if left.len() < right.len() {
                            assert(first_smaller(left, right, n as int));
                        } else if right.len() < left.len() {
                            assert(first_smaller(right, left, n as int));
                        } else {
                            assert(left =~= right);
                        }
                    }
                }

                if i > 0 {
                    let last = result@.len() - 1;
                    assert(vstd::utf8::encode_utf8(result@[last]@) == vstd::utf8::encode_utf8(input[i - 1]@));
                    assert(!before(vstd::utf8::encode_utf8(input[i as int]@), vstd::utf8::encode_utf8(input[i - 1]@)));
                    vstd::utf8::encode_utf8_decode_utf8(input[i-1]@);
                    vstd::utf8::encode_utf8_decode_utf8(value@);
                    compare_result_lemma(vstd::utf8::encode_utf8(input[i - 1]@), vstd::utf8::encode_utf8(value@));
                    assert(before(vstd::utf8::encode_utf8(result@[last]@), vstd::utf8::encode_utf8(value@)));
                    assert forall|j: int| 0 <= j < result@.len()
                        implies before(vstd::utf8::encode_utf8((#[trigger] result@[j])@), vstd::utf8::encode_utf8(value@)) by {
                        if j < last {
                            transitive(vstd::utf8::encode_utf8(result@[j]@), vstd::utf8::encode_utf8(result@[last]@), vstd::utf8::encode_utf8(value@));
                        }
                    }
                }
            }
            result.push(value);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(strictly_sorted(result@));
                assert(vstd::utf8::encode_utf8(result@.last()@) == vstd::utf8::encode_utf8(value@));
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn push_membership(values: Seq<&str>, value: &str, query: Seq<u8>)
                ensures has_value(values.push(value), query) <==> has_value(values, query) || vstd::utf8::encode_utf8(value@) == query,
            {
                let extended = values.push(value);
                if has_value(extended, query) {
                    let index = choose|index: int| 0 <= index < extended.len() && #[trigger] vstd::utf8::encode_utf8(extended[index]@) == query;
                    if index < values.len() {
                        assert(vstd::utf8::encode_utf8(values[index]@) == query);
                    }
                }
                if has_value(values, query) {
                    let index = choose|index: int| 0 <= index < values.len() && #[trigger] vstd::utf8::encode_utf8(values[index]@) == query;
                    assert(vstd::utf8::encode_utf8(extended[index]@) == query);
                }
                if vstd::utf8::encode_utf8(value@) == query {
                    assert(vstd::utf8::encode_utf8(extended[values.len() as int]@) == query);
                }
            }

            if !append {
                assert(vstd::utf8::encode_utf8(value@) == vstd::utf8::encode_utf8(input[i - 1]@));
                assert(vstd::utf8::encode_utf8(prefix.last()@) == vstd::utf8::encode_utf8(value@));
                assert(has_value(prefix, vstd::utf8::encode_utf8(value@)));
            }
            assert forall |b: Seq<u8>| #[trigger] has_value(result@, b) <==>
                (exists|j: int| 0 <= j < i + 1 && #[trigger] vstd::utf8::encode_utf8(input[j]@) == b) by {
                if append {
                    push_membership(prefix, value, b);
                }
                if has_value(result@, b) {
                    if b == vstd::utf8::encode_utf8(value@) {
                        assert(vstd::utf8::encode_utf8(input[i as int]@) == b);
                    } else {
                        assert(has_value(prefix, b));
                        let j = choose|j: int| 0 <= j < i && #[trigger] vstd::utf8::encode_utf8(input[j]@) == b;
                        assert(0 <= j < i + 1 && vstd::utf8::encode_utf8(input[j]@) == b);
                    }
                }
                if exists|j: int| 0 <= j < i + 1 && #[trigger] vstd::utf8::encode_utf8(input[j]@) == b {
                    let j = choose|j: int| 0 <= j < i + 1 && #[trigger] vstd::utf8::encode_utf8(input[j]@) == b;
                    if j < i {
                        assert(has_value(prefix, b));
                    } else {
                        assert(b == vstd::utf8::encode_utf8(value@));
                    }
                }
            }
        }
        i += 1;
    }
    result
}

/// Produce a sorted union of the supplied names.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_name_union_rule(values@, result@)))]
pub fn canonical_service_names(mut values: Vec<&str>) -> Vec<&str> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {let ghost original = values@;}
    sort_service_names(&mut values);
    let result = unique_sorted_service_names(values.as_slice());
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn permutation_preserves_membership(original: Seq<&str>, reordered: Seq<&str>, query: Seq<u8>)
            requires original.to_multiset() == reordered.to_multiset(),
            ensures has_value(original, query) == has_value(reordered, query),
        {
            original.to_multiset_ensures();
            reordered.to_multiset_ensures();
            if has_value(original, query) {
                let index = choose|i: int| 0 <= i < original.len() && #[trigger] vstd::utf8::encode_utf8(original[i]@) == query;
                let value = original[index];
                original.lemma_index_contains(index);
                assert(original.to_multiset().count(value) > 0);
                assert(reordered.to_multiset().count(value) > 0);
                assert(reordered.contains(value));
                let j = reordered.lemma_contains_to_index(value);
                assert(vstd::utf8::encode_utf8(reordered[j]@) == query);
            }
            if has_value(reordered, query) {
                let index = choose|i: int| 0 <= i < reordered.len() && #[trigger] vstd::utf8::encode_utf8(reordered[i]@) == query;
                let value = reordered[index];
                reordered.lemma_index_contains(index);
                assert(reordered.to_multiset().count(value) > 0);
                assert(original.to_multiset().count(value) > 0);
                assert(original.contains(value));
                let j = original.lemma_contains_to_index(value);
                assert(vstd::utf8::encode_utf8(original[j]@) == query);
            }
        }

        assert forall|query: Seq<u8>| #[trigger] has_value(result@, query) <==> has_value(original, query) by {
            permutation_preserves_membership(original, values@, query);
        }
    }
    result
}

/// Borrow the original names in order after the existing prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures names_appended(old(names)@, final(names)@, services@)))]
pub fn append_service_names<'a>(names: &mut Vec<&'a str>, services: &'a [ServiceId]) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {let ghost start = names@;}
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= services.len(),
            names_appended(start, names@, services@.take(i as int)),
        decreases services.len() - i,
    ))]
    while i < services.len() {
        let text = services[i].0.as_str();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {let ghost previous = names@;}
        names.push(text);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = services@.take(i as int);
            let next = services@.take(i as int + 1);
            services@.lemma_take_succ_push(i as int);
            assert(next == prefix.push(services@[i as int]));
            assert forall|j: int| 0 <= j < next.len()
                implies names@[start.len() + j]@ == (#[trigger] next[j]).0@ by {
                if j < i {
                    assert(next[j] == prefix[j]);
                    assert(names@[start.len() + j] == previous[start.len() + j]);
                }
            }
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(services@.take(i as int) =~= services@); }
}

/// Copy borrowed names into identifiers in the same order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_names_match(result@, names@)))]
pub fn own_service_ids(names: &[&str]) -> Vec<ServiceId> {
    let mut result = Vec::with_capacity(names.len());
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= names.len(),
            owned_names_match(result@, names@.take(i as int)),
        decreases names.len() - i,
    ))]
    while i < names.len() {
        let owned = ServiceId(names[i].to_owned());
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {let ghost previous = result@;}
        result.push(owned);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = names@.take(i as int);
            let next = names@.take(i as int + 1);
            names@.lemma_take_succ_push(i as int);
            assert forall|j: int| 0 <= j < result@.len()
                implies (#[trigger] result@[j]).0@ == next[j]@ by {
                if j < i {
                    assert(next[j] == prefix[j]);
                    assert(result@[j] == previous[j]);
                }
            }
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(names@.take(i as int) =~= names@); }
    result
}

/// Copy an explicit scope exactly, including repeated entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_service_sequence(result@, scope@)))]
pub fn copy_scope_service_ids(scope: &[ServiceId]) -> Vec<ServiceId> {
    let mut result = Vec::with_capacity(scope.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= scope.len(),
            same_service_sequence(result@, scope@.take(index as int)),
        decreases scope.len() - index,
    ))]
    while index < scope.len() {
        let service = ServiceId(scope[index].0.clone());
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {let ghost before = result@;}
        result.push(service);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = scope@.take(index as int);
            let next = scope@.take(index as int + 1);
            scope@.lemma_take_succ_push(index as int);
            assert forall|i: int| 0 <= i < result@.len()
                implies (#[trigger] result@[i]).0@ == next[i].0@ by {
                if i < index {
                    assert(next[i] == prefix[i]);
                    assert(result@[i] == before[i]);
                }
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(scope@.take(index as int) =~= scope@); }
    result
}

/// Use an explicit scope when present. Otherwise return the sorted legacy union.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_reaches(scope, initial, grants, result@)))]
pub fn resolve_service_reaches(scope: Option<&[ServiceId]>, initial: &[ServiceId], grants: &[SandboxServiceGrant]) -> Vec<ServiceId> {
    if let Some(scope) = scope {
        return copy_scope_service_ids(scope);
    }
    let mut names = Vec::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {let ghost empty = names@;}
    append_service_names(&mut names, initial);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn append_names_membership(
            old_names: Seq<&str>, names: Seq<&str>, services: Seq<ServiceId>, query: Seq<u8>,
        )
            requires names_appended(old_names, names, services),
            ensures has_value(names, query) <==> has_value(old_names, query) || service_has_value(services, query),
        {
            assert(names.len() == old_names.len() + services.len());
            if has_value(names, query) {
                let i = choose|i: int| 0 <= i < names.len() && #[trigger] vstd::utf8::encode_utf8(names[i]@) == query;
                if i < old_names.len() {
                    assert(names[i]@ == old_names[i]@);
                    assert(has_value(old_names, query));
                } else {
                    let j = i - old_names.len();
                    assert(names[i]@ == services[j].0@);
                    assert(service_has_value(services, query));
                }
            }
            if has_value(old_names, query) {
                let i = choose|i: int| 0 <= i < old_names.len() && #[trigger] vstd::utf8::encode_utf8(old_names[i]@) == query;
                assert(names[i] == old_names[i]);
                assert(has_value(names, query));
            }
            if service_has_value(services, query) {
                let i = choose|i: int| 0 <= i < services.len() && #[trigger] vstd::utf8::encode_utf8(services[i].0@) == query;
                assert(names[old_names.len() + i]@ == services[i].0@);
                assert(has_value(names, query));
            }
        }

        assert forall|query: Seq<u8>| #[trigger] has_value(names@, query)
            <==> initial_or_granted(initial@, grants@, 0, query) by {
            append_names_membership(empty, names@, initial@, query);
        }
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= grants.len(),
            forall|query: Seq<u8>| #[trigger] has_value(names@, query)
                <==> initial_or_granted(initial@, grants@, i as int, query),
        decreases grants.len() - i,
    ))]
    while i < grants.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {let ghost prior = names@;}
        let services = grants[i].services.as_slice();
        append_service_names(&mut names, services);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn append_names_membership(
                old_names: Seq<&str>, names: Seq<&str>, services: Seq<ServiceId>, query: Seq<u8>,
            )
                requires names_appended(old_names, names, services),
                ensures has_value(names, query) <==> has_value(old_names, query) || service_has_value(services, query),
            {
                assert(names.len() == old_names.len() + services.len());
                if has_value(names, query) {
                    let i = choose|i: int| 0 <= i < names.len() && #[trigger] vstd::utf8::encode_utf8(names[i]@) == query;
                    if i < old_names.len() {
                        assert(names[i]@ == old_names[i]@);
                        assert(has_value(old_names, query));
                    } else {
                        let j = i - old_names.len();
                        assert(names[i]@ == services[j].0@);
                        assert(service_has_value(services, query));
                    }
                }
                if has_value(old_names, query) {
                    let i = choose|i: int| 0 <= i < old_names.len() && #[trigger] vstd::utf8::encode_utf8(old_names[i]@) == query;
                    assert(names[i] == old_names[i]);
                    assert(has_value(names, query));
                }
                if service_has_value(services, query) {
                    let i = choose|i: int| 0 <= i < services.len() && #[trigger] vstd::utf8::encode_utf8(services[i].0@) == query;
                    assert(names[old_names.len() + i]@ == services[i].0@);
                    assert(has_value(names, query));
                }
            }

            proof fn legacy_grants_add_one(initial: Seq<ServiceId>, grants: Seq<SandboxServiceGrant>, limit: int, query: Seq<u8>)
                requires 0 <= limit < grants.len(),
                ensures initial_or_granted(initial, grants, limit + 1, query)
                    <==> initial_or_granted(initial, grants, limit, query) || service_has_value(grants[limit].services@, query),
            {
                if exists|i: int, j: int| 0 <= i < limit + 1 && 0 <= j < grants[i].services@.len()
                    && #[trigger] vstd::utf8::encode_utf8(grants[i].services@[j].0@) == query {
                    let (i, j) = choose|i: int, j: int| 0 <= i < limit + 1 && 0 <= j < grants[i].services@.len()
                        && #[trigger] vstd::utf8::encode_utf8(grants[i].services@[j].0@) == query;
                    if i == limit {
                        assert(service_has_value(grants[limit].services@, query));
                    }
                }
                if service_has_value(grants[limit].services@, query) {
                    let j = choose|j: int| 0 <= j < grants[limit].services@.len()
                        && #[trigger] vstd::utf8::encode_utf8(grants[limit].services@[j].0@) == query;
                    assert(initial_or_granted(initial, grants, limit + 1, query));
                }
            }

            assert forall|query: Seq<u8>| #[trigger] has_value(names@, query)
                <==> initial_or_granted(initial@, grants@, i as int + 1, query) by {
                append_names_membership(prior, names@, services@, query);
                legacy_grants_add_one(initial@, grants@, i as int, query);
            }
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {let ghost original = names@;}
    let names = canonical_service_names(names);
    let result = own_service_ids(names.as_slice());
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn owned_match_borrowed(owned: Seq<ServiceId>, borrowed: Seq<&str>)
            requires owned_names_match(owned, borrowed),
            ensures
                forall|query: Seq<u8>| #[trigger] service_has_value(owned, query) <==> has_value(borrowed, query),
                strictly_sorted(borrowed) ==> forall|i: int, j: int| #![trigger owned[i], owned[j]]
                    0 <= i < j < owned.len() ==> before(vstd::utf8::encode_utf8(owned[i].0@), vstd::utf8::encode_utf8(owned[j].0@)),
        {
            assert(owned.len() == borrowed.len());
            assert forall|i: int| 0 <= i < owned.len() implies #[trigger] owned[i].0@ == borrowed[i]@ by {}
            assert forall|query: Seq<u8>| #[trigger] service_has_value(owned, query) <==> has_value(borrowed, query) by {
                if service_has_value(owned, query) {
                    let i = choose|i: int| 0 <= i < owned.len() && #[trigger] vstd::utf8::encode_utf8(owned[i].0@) == query;
                    assert(vstd::utf8::encode_utf8(borrowed[i]@) == query);
                }
                if has_value(borrowed, query) {
                    let i = choose|i: int| 0 <= i < borrowed.len() && #[trigger] vstd::utf8::encode_utf8(borrowed[i]@) == query;
                    assert(vstd::utf8::encode_utf8(owned[i].0@) == query);
                }
            }
            if strictly_sorted(borrowed) {
                assert forall|i: int, j: int| 0 <= i < j < owned.len()
                    implies #[trigger] before(vstd::utf8::encode_utf8(owned[i].0@), vstd::utf8::encode_utf8(owned[j].0@)) by {
                    assert(before(vstd::utf8::encode_utf8(borrowed[i]@), vstd::utf8::encode_utf8(borrowed[j]@)));
                }
            }
        }

        owned_match_borrowed(result@, names@);
        assert forall|query: Seq<u8>| #[trigger] service_has_value(result@, query)
            <==> initial_or_granted(initial@, grants@, grants@.len() as int, query) by {
            assert(has_value(names@, query) == has_value(original, query));
        }
    }
    result
}
