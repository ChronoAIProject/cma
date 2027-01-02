//! Qualification of the complete collection set observed by runtime activity.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_activity_collection_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedCollectionIdentity<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub read_only: bool,
    pub uuid: u128,
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures runtime_activity_collection_contains_rule(expected, name, found),
))]
pub fn contains_runtime_activity_collection(expected: &[&str], name: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected.len(),
            forall |position: int| 0 <= position < index ==> (#[trigger] expected@[position])@ != name@,
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        if expected[index] == name {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(distinct =>
    ensures runtime_activity_collection_distinct_rule(rows, index, distinct),
))]
pub fn other_runtime_activity_collections_are_distinct(
    rows: &[ObservedCollectionIdentity<'_>],
    index: usize,
) -> bool {
    if index >= rows.len() {
        return false;
    }
    let mut previous = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index < rows.len(), previous <= index,
            forall |position: int| 0 <= position < previous ==>
                distinct_collections(#[trigger] rows@[position], rows@[index as int]),
        decreases index - previous,
    ))]
    while previous < index {
        let row = rows[index];
        let earlier = rows[previous];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(row == rows@[index as int]);
            assert(earlier == rows@[previous as int]);
        }
        if earlier.name == row.name || earlier.uuid == row.uuid {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!distinct_collections(rows@[previous as int], rows@[index as int]));
                assert(!distinct_collection_prefix(rows@, index as int));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(distinct_collections(rows@[previous as int], rows@[index as int]));
        }
        previous += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures runtime_activity_collection_inventory_rule(expected, rows, valid),
))]
pub fn valid_runtime_activity_collection_inventory(
    expected: &[&str],
    rows: &[ObservedCollectionIdentity<'_>],
) -> bool {
    if rows.len() != expected.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), rows.len() == expected.len(),
            forall |position: int| 0 <= position < index ==>
                qualified_collection(expected@, #[trigger] rows@[position]),
            forall |position: int| 0 <= position < index ==> #[trigger] distinct_collection_prefix(rows@, position),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = &rows[index];
        if row.kind != "collection"
            || row.read_only
            || !contains_runtime_activity_collection(expected, row.name)
        {
            return false;
        }
        if !other_runtime_activity_collections_are_distinct(rows, index) {
            return false;
        }
        index += 1;
    }
    true
}
