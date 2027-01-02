use cma_types::content_digest::order::{cmp_rule, first_difference, key_order, lex_less, ordered_permutation, symbol};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn effective_reach_source_result<T>(
    scope: Option<&[T]>,
    result: EffectiveReachSource<T>,
) -> bool {
    match scope {
        Some(services) => result matches EffectiveReachSource::Scope(observed) && observed == services,
        None => result is CanonicalUnion,
    }
}

pub open spec fn entry_member(entries: Seq<(&str, ())>, key: Seq<u8>) -> bool {
    exists |i: int| 0 <= i < entries.len() && (#[trigger] entries[i]).0.spec_bytes() == key
}

pub open spec fn text_member(entries: Seq<&str>, key: Seq<u8>) -> bool {
    exists |i: int| 0 <= i < entries.len() && (#[trigger] entries[i]).spec_bytes() == key
}

pub open spec fn increasing_text(entries: Seq<&str>) -> bool {
    forall |i: int, j: int| 0 <= i < j < entries.len()
        ==> lex_less((#[trigger] entries[i]).spec_bytes(), (#[trigger] entries[j]).spec_bytes())
}

pub open spec fn canonical_reach_union_result(input: Seq<(&str, ())>, output: Seq<&str>) -> bool {
    &&& increasing_text(output)
    &&& matching_members(input, output)
}

pub open spec fn matching_members(input: Seq<(&str, ())>, output: Seq<&str>) -> bool {
    forall |key: Seq<u8>| #[trigger] text_member(output, key) == #[trigger] entry_member(input, key)
}

proof fn entry_append(before: Seq<(&str, ())>, entry: (&str, ()), key: Seq<u8>)
    ensures
        entry_member(before.push(entry), key) == (entry_member(before, key) || entry.0.spec_bytes() == key),
{
    let after = before.push(entry);
    if entry_member(after, key) {
        let i = choose |i: int| 0 <= i < after.len() && after[i].0.spec_bytes() == key;
        if i < before.len() {
            assert(before[i] == after[i]);
        } else {
            assert(i == before.len() && after[i] == entry);
        }
    }
    if entry_member(before, key) {
        let i = choose |i: int| 0 <= i < before.len() && before[i].0.spec_bytes() == key;
        assert(after[i] == before[i]);
    }
    assert(after[before.len() as int] == entry);
}

proof fn reach_append(before: Seq<&str>, entry: &str, key: Seq<u8>)
    ensures
        text_member(before.push(entry), key) == (text_member(before, key) || entry.spec_bytes() == key),
{
    let after = before.push(entry);
    if text_member(after, key) {
        let i = choose |i: int| 0 <= i < after.len() && after[i].spec_bytes() == key;
        if i < before.len() {
            assert(before[i] == after[i]);
        } else {
            assert(i == before.len() && after[i] == entry);
        }
    }
    if text_member(before, key) {
        let i = choose |i: int| 0 <= i < before.len() && before[i].spec_bytes() == key;
        assert(after[i] == before[i]);
    }
    assert(after[before.len() as int] == entry);
}

proof fn same_entry_members(left: Seq<(&str, ())>, right: Seq<(&str, ())>)
    requires left.to_multiset() == right.to_multiset(),
    ensures forall |key: Seq<u8>| #[trigger] entry_member(left, key) == #[trigger] entry_member(right, key),
{
    broadcast use vstd::seq_lib::group_seq_properties;
    broadcast use vstd::seq_lib::group_to_multiset_ensures;
    assert forall |key: Seq<u8>| entry_member(left, key) == entry_member(right, key) by {
        if entry_member(left, key) {
            let i = choose |i: int| 0 <= i < left.len() && left[i].0.spec_bytes() == key;
            assert(left.contains(left[i]));
            assert(left.to_multiset().count(left[i]) > 0);
            assert(right.to_multiset().count(left[i]) > 0);
            assert(right.contains(left[i]));
            let j = choose |j: int| 0 <= j < right.len() && right[j] == left[i];
            assert(right[j].0.spec_bytes() == key);
        }
        if entry_member(right, key) {
            let i = choose |i: int| 0 <= i < right.len() && right[i].0.spec_bytes() == key;
            assert(right.contains(right[i]));
            assert(right.to_multiset().count(right[i]) > 0);
            assert(left.to_multiset().count(right[i]) > 0);
            assert(left.contains(right[i]));
            let j = choose |j: int| 0 <= j < left.len() && left[j] == right[i];
            assert(left[j].0.spec_bytes() == key);
        }
    }
}

proof fn exclusive_order(a: Seq<u8>, b: Seq<u8>)
    ensures lex_less(a, b) ==> a != b && !lex_less(b, a),
{
    if lex_less(a, b) {
        let i = choose |i: int| first_difference(a, b, i);
        if lex_less(b, a) {
            let j = choose |j: int| first_difference(b, a, j);
            if i < j {
                assert(symbol(a, i) == symbol(b, i));
            } else if j < i {
                assert(symbol(b, j) == symbol(a, j));
            }
        }
    }
}

proof fn transitive_order(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
    requires lex_less(a, b), lex_less(b, c),
    ensures lex_less(a, c),
{
    let i = choose |i: int| first_difference(a, b, i);
    let j = choose |j: int| first_difference(b, c, j);
    let k = if i <= j { i } else { j };
    if i < j {
        assert(symbol(b, k) == symbol(c, k));
    } else if j < i {
        assert(symbol(a, k) == symbol(b, k));
    }
    assert forall |l: int| 0 <= l < k implies #[trigger] symbol(a, l) == #[trigger] symbol(c, l) by {
        assert(symbol(a, l) == symbol(b, l));
        assert(symbol(b, l) == symbol(c, l));
    }
    assert(first_difference(a, c, k));
}

}
