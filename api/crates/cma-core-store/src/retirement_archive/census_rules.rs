//! Census membership and duplicate checks for the original stored manifest.

use crate::rules::namespace_in_census;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("census_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures archive_collection_census_rule(observed@, expected@, matches),
))]
pub fn collection_census_matches(observed: &[&str], expected: &[&str]) -> bool {
    if observed.len() != expected.len() {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(), observed.len() == expected.len(),
            forall |i: int, j: int| 0 <= i < index && i < j < observed.len()
                ==> observed@[i]@ != observed@[j]@,
            forall |i: int| 0 <= i < index ==> census_has_namespace(observed@, expected@[i]),
        decreases observed.len() - index
    ))]
    while index < observed.len() {
        if !namespace_in_census(observed, expected[index]) {
            return false;
        }

        let mut other = index + 1;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index < other <= observed.len(), observed.len() == expected.len(),
                forall |i: int, j: int| 0 <= i < index && i < j < observed.len()
                    ==> observed@[i]@ != observed@[j]@,
                forall |j: int| index < j < other ==> observed@[index as int]@ != observed@[j]@,
                forall |i: int| 0 <= i <= index ==> census_has_namespace(observed@, expected@[i]),
            decreases observed.len() - other
        ))]
        while other < observed.len() {
            if observed[index] == observed[other] {
                return false;
            }
            other += 1;
        }
        index += 1;
    }
    true
}
