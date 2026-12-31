//! Decisions before and after an indexed retirement source transition.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("indexed_deactivation_rules_spec.rs");

use crate::enforcement::exact_bytes;
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InventoryContext<'a> {
    pub store: &'a [u8],
    pub generation: &'a [u8],
    pub sandbox: &'a [u8],
    pub home: &'a [u8],
    pub roots: [&'a [u8]; 3],
    pub admission: &'a [u8],
    pub accounting: &'a [i64; 5],
    pub geometry: &'a [i64; 4],
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures immutable_inventory_context_rule(before, after, equal)))]
pub fn immutable_inventory_context_matches(
    before: InventoryContext<'_>, after: InventoryContext<'_>,
) -> bool {
    exact_bytes(before.store, after.store)
        && exact_bytes(before.generation, after.generation)
        && exact_bytes(before.sandbox, after.sandbox)
        && exact_bytes(before.home, after.home)
        && exact_bytes(before.roots[0], after.roots[0])
        && exact_bytes(before.roots[1], after.roots[1])
        && exact_bytes(before.roots[2], after.roots[2])
        && exact_bytes(before.admission, after.admission)
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures inventory_context_rule(before, after, equal)))]
pub fn inventory_context_matches(before: InventoryContext<'_>, after: InventoryContext<'_>) -> bool {
    immutable_inventory_context_matches(before, after)
        && same_counters(before.accounting, after.accounting)
        && same_counters(before.geometry, after.geometry)
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures inventory_counters_rule(left@, right@, equal)))]
pub fn same_counters(left: &[i64], right: &[i64]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= left@.len(),
            left@.len() == right@.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases left@.len() - index,
    ))]
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(left@ =~= right@);
    }
    true
}
