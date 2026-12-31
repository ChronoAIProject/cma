verus! {

pub open spec fn byte_or_end(bytes: Seq<u8>, i: int) -> int {
    if i < bytes.len() { bytes[i] as int } else { -1 }
}

pub open spec fn first_smaller(left: Seq<u8>, right: Seq<u8>, i: int) -> bool {
    &&& 0 <= i < right.len()
    &&& byte_or_end(left, i) < right[i]
    &&& forall|j: int| 0 <= j < i ==> byte_or_end(left, j) == #[trigger] right[j]
}

pub open spec fn before(left: Seq<u8>, right: Seq<u8>) -> bool {
    exists|i: int| #[trigger] first_smaller(left, right, i)
}

pub open spec fn service_byte_order_rule(left: Seq<u8>, right: Seq<u8>, result: Ordering) -> bool {
    match result {
        Ordering::Less => before(left, right),
        Ordering::Equal => left == right,
        Ordering::Greater => before(right, left),
    }
}

pub proof fn transitive(left: Seq<u8>, middle: Seq<u8>, right: Seq<u8>)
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

pub proof fn asymmetric(left: Seq<u8>, right: Seq<u8>)
    ensures before(left, right) ==> !before(right, left),
{
    if before(left, right) && before(right, left) {
        transitive(left, right, left);
        assert(!before(left, left));
    }
}

pub proof fn order_is_unique(left: Seq<u8>, right: Seq<u8>, a: Ordering, b: Ordering)
    requires service_byte_order_rule(left, right, a), service_byte_order_rule(left, right, b),
    ensures a == b,
{
    asymmetric(left, right);
    assert(!before(left, left));
    assert(!before(right, right));
}

pub open spec fn sorted(values: Seq<&str>) -> bool {
    forall |i: int, j: int| #![trigger values[i], values[j]]
        0 <= i < j < values.len() ==> !before(encode_utf8(values[j]@), encode_utf8(values[i]@))
}

pub open spec fn has_value(values: Seq<&str>, bytes: Seq<u8>) -> bool {
    exists|index: int| 0 <= index < values.len() && #[trigger] encode_utf8(values[index]@) == bytes
}

pub proof fn push_membership(values: Seq<&str>, value: &str, query: Seq<u8>)
    ensures has_value(values.push(value), query) <==> has_value(values, query) || encode_utf8(value@) == query,
{
    let extended = values.push(value);
    if has_value(extended, query) {
        let index = choose|index: int| 0 <= index < extended.len() && #[trigger] encode_utf8(extended[index]@) == query;
        if index < values.len() {
            assert(encode_utf8(values[index]@) == query);
        }
    }
    if has_value(values, query) {
        let index = choose|index: int| 0 <= index < values.len() && #[trigger] encode_utf8(values[index]@) == query;
        assert(encode_utf8(extended[index]@) == query);
    }
    if encode_utf8(value@) == query {
        assert(encode_utf8(extended[values.len() as int]@) == query);
    }
}

pub open spec fn strictly_sorted(values: Seq<&str>) -> bool {
    forall|i: int, j: int| #![trigger values[i], values[j]]
        0 <= i < j < values.len() ==> before(encode_utf8(values[i]@), encode_utf8(values[j]@))
}

pub proof fn earliest_difference(left: Seq<u8>, right: Seq<u8>, mismatch: int) -> (first: int)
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

pub proof fn compare_result_lemma(left: Seq<u8>, right: Seq<u8>)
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

pub proof fn permutation_preserves_membership(original: Seq<&str>, reordered: Seq<&str>, query: Seq<u8>)
    requires original.to_multiset() == reordered.to_multiset(),
    ensures has_value(original, query) == has_value(reordered, query),
{
    original.to_multiset_ensures();
    reordered.to_multiset_ensures();
    if has_value(original, query) {
        let index = choose|i: int| 0 <= i < original.len() && #[trigger] encode_utf8(original[i]@) == query;
        let value = original[index];
        original.lemma_index_contains(index);
        assert(original.to_multiset().count(value) > 0);
        assert(reordered.to_multiset().count(value) > 0);
        assert(reordered.contains(value));
        let j = reordered.lemma_contains_to_index(value);
        assert(encode_utf8(reordered[j]@) == query);
    }
    if has_value(reordered, query) {
        let index = choose|i: int| 0 <= i < reordered.len() && #[trigger] encode_utf8(reordered[i]@) == query;
        let value = reordered[index];
        reordered.lemma_index_contains(index);
        assert(reordered.to_multiset().count(value) > 0);
        assert(original.to_multiset().count(value) > 0);
        assert(original.contains(value));
        let j = original.lemma_contains_to_index(value);
        assert(encode_utf8(original[j]@) == query);
    }
}

pub open spec fn names_appended(old_names: Seq<&str>, names: Seq<&str>, services: Seq<ServiceId>) -> bool {
    &&& names.len() == old_names.len() + services.len()
    &&& forall|i: int| 0 <= i < old_names.len() ==> #[trigger] names[i] == old_names[i]
    &&& forall|i: int| 0 <= i < services.len() ==> names[old_names.len() + i]@ == (#[trigger] services[i]).0@
}

pub open spec fn owned_names_match(owned: Seq<ServiceId>, borrowed: Seq<&str>) -> bool {
    &&& owned.len() == borrowed.len()
    &&& forall |i: int| 0 <= i < owned.len() ==> (#[trigger] owned[i]).0@ == borrowed[i]@
}

pub open spec fn same_service_sequence(left: Seq<ServiceId>, right: Seq<ServiceId>) -> bool {
    left.len() == right.len() && forall|i: int| 0 <= i < left.len()
        ==> (#[trigger] left[i]).0@ == right[i].0@
}

pub open spec fn initial_or_granted(
    initial: Seq<ServiceId>, grants: Seq<SandboxServiceGrant>, limit: int, query: Seq<u8>,
) -> bool {
    ||| exists|j: int| 0 <= j < initial.len() && #[trigger] encode_utf8(initial[j].0@) == query
    ||| exists|i: int, j: int| 0 <= i < limit && 0 <= j < grants[i].services@.len()
        && #[trigger] encode_utf8(grants[i].services@[j].0@) == query
}

pub open spec fn service_has_value(services: Seq<ServiceId>, query: Seq<u8>) -> bool {
    exists|i: int| 0 <= i < services.len() && #[trigger] encode_utf8(services[i].0@) == query
}

pub proof fn append_names_membership(
    old_names: Seq<&str>, names: Seq<&str>, services: Seq<ServiceId>, query: Seq<u8>,
)
    requires names_appended(old_names, names, services),
    ensures has_value(names, query) <==> has_value(old_names, query) || service_has_value(services, query),
{
    assert(names.len() == old_names.len() + services.len());
    if has_value(names, query) {
        let i = choose|i: int| 0 <= i < names.len() && #[trigger] encode_utf8(names[i]@) == query;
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
        let i = choose|i: int| 0 <= i < old_names.len() && #[trigger] encode_utf8(old_names[i]@) == query;
        assert(names[i] == old_names[i]);
        assert(has_value(names, query));
    }
    if service_has_value(services, query) {
        let i = choose|i: int| 0 <= i < services.len() && #[trigger] encode_utf8(services[i].0@) == query;
        assert(names[old_names.len() + i]@ == services[i].0@);
        assert(has_value(names, query));
    }
}

pub proof fn legacy_grants_add_one(initial: Seq<ServiceId>, grants: Seq<SandboxServiceGrant>, limit: int, query: Seq<u8>)
    requires 0 <= limit < grants.len(),
    ensures initial_or_granted(initial, grants, limit + 1, query)
        <==> initial_or_granted(initial, grants, limit, query) || service_has_value(grants[limit].services@, query),
{
    if exists|i: int, j: int| 0 <= i < limit + 1 && 0 <= j < grants[i].services@.len()
        && #[trigger] encode_utf8(grants[i].services@[j].0@) == query {
        let (i, j) = choose|i: int, j: int| 0 <= i < limit + 1 && 0 <= j < grants[i].services@.len()
            && #[trigger] encode_utf8(grants[i].services@[j].0@) == query;
        if i == limit {
            assert(service_has_value(grants[limit].services@, query));
        }
    }
    if service_has_value(grants[limit].services@, query) {
        let j = choose|j: int| 0 <= j < grants[limit].services@.len()
            && #[trigger] encode_utf8(grants[limit].services@[j].0@) == query;
        assert(initial_or_granted(initial, grants, limit + 1, query));
    }
}

pub proof fn owned_match_borrowed(owned: Seq<ServiceId>, borrowed: Seq<&str>)
    requires owned_names_match(owned, borrowed),
    ensures
        forall|query: Seq<u8>| #[trigger] service_has_value(owned, query) <==> has_value(borrowed, query),
        strictly_sorted(borrowed) ==> forall|i: int, j: int| #![trigger owned[i], owned[j]]
            0 <= i < j < owned.len() ==> before(encode_utf8(owned[i].0@), encode_utf8(owned[j].0@)),
{
    assert(owned.len() == borrowed.len());
    assert forall|i: int| 0 <= i < owned.len() implies #[trigger] owned[i].0@ == borrowed[i]@ by {}
    assert forall|query: Seq<u8>| #[trigger] service_has_value(owned, query) <==> has_value(borrowed, query) by {
        if service_has_value(owned, query) {
            let i = choose|i: int| 0 <= i < owned.len() && #[trigger] encode_utf8(owned[i].0@) == query;
            assert(encode_utf8(borrowed[i]@) == query);
        }
        if has_value(borrowed, query) {
            let i = choose|i: int| 0 <= i < borrowed.len() && #[trigger] encode_utf8(borrowed[i]@) == query;
            assert(encode_utf8(owned[i].0@) == query);
        }
    }
    if strictly_sorted(borrowed) {
        assert forall|i: int, j: int| 0 <= i < j < owned.len()
            implies #[trigger] before(encode_utf8(owned[i].0@), encode_utf8(owned[j].0@)) by {
            assert(before(encode_utf8(borrowed[i]@), encode_utf8(borrowed[j]@)));
        }
    }
}

pub open spec fn exact_reaches(
    scope: Option<&[ServiceId]>, initial: &[ServiceId], grants: &[SandboxServiceGrant], reaches: Seq<ServiceId>,
) -> bool {
    match scope {
        Some(scope) => same_service_sequence(reaches, scope@),
        None => {
            &&& forall|i: int, j: int| #![trigger reaches[i], reaches[j]]
                0 <= i < j < reaches.len() ==> before(encode_utf8(reaches[i].0@), encode_utf8(reaches[j].0@))
            &&& forall|query: Seq<u8>|
                #[trigger] service_has_value(reaches, query)
                    <==> initial_or_granted(initial@, grants@, grants@.len() as int, query)
        }
    }
}
pub open spec fn service_name_sort_rule(old: Seq<&str>, result: Seq<&str>) -> bool {
    sorted(result) && result.to_multiset() == old.to_multiset()
}

pub open spec fn unique_service_name_rule(old: Seq<&str>, result: Seq<&str>) -> bool {
    strictly_sorted(result)
        && forall|query: Seq<u8>| #[trigger] has_value(result, query) <==> has_value(old, query)
}

pub open spec fn service_name_union_rule(old: Seq<&str>, result: Seq<&str>) -> bool {
    strictly_sorted(result)
        && forall|query: Seq<u8>| #[trigger] has_value(result, query) <==> has_value(old, query)
}

} // verus!
