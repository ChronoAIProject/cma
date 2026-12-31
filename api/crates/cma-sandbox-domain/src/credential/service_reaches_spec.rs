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

pub open spec fn sorted(values: Seq<&str>) -> bool {
    forall |i: int, j: int| #![trigger values[i], values[j]]
        0 <= i < j < values.len() ==> !before(vstd::utf8::encode_utf8(values[j]@), vstd::utf8::encode_utf8(values[i]@))
}

pub open spec fn has_value(values: Seq<&str>, bytes: Seq<u8>) -> bool {
    exists|index: int| 0 <= index < values.len() && #[trigger] vstd::utf8::encode_utf8(values[index]@) == bytes
}

pub open spec fn strictly_sorted(values: Seq<&str>) -> bool {
    forall|i: int, j: int| #![trigger values[i], values[j]]
        0 <= i < j < values.len() ==> before(vstd::utf8::encode_utf8(values[i]@), vstd::utf8::encode_utf8(values[j]@))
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
    ||| exists|j: int| 0 <= j < initial.len() && #[trigger] vstd::utf8::encode_utf8(initial[j].0@) == query
    ||| exists|i: int, j: int| 0 <= i < limit && 0 <= j < grants[i].services@.len()
        && #[trigger] vstd::utf8::encode_utf8(grants[i].services@[j].0@) == query
}

pub open spec fn service_has_value(services: Seq<ServiceId>, query: Seq<u8>) -> bool {
    exists|i: int| 0 <= i < services.len() && #[trigger] vstd::utf8::encode_utf8(services[i].0@) == query
}

pub open spec fn exact_reaches(
    scope: Option<&[ServiceId]>, initial: &[ServiceId], grants: &[SandboxServiceGrant], reaches: Seq<ServiceId>,
) -> bool {
    match scope {
        Some(scope) => same_service_sequence(reaches, scope@),
        None => {
            &&& forall|i: int, j: int| #![trigger reaches[i], reaches[j]]
                0 <= i < j < reaches.len() ==> before(vstd::utf8::encode_utf8(reaches[i].0@), vstd::utf8::encode_utf8(reaches[j].0@))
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
