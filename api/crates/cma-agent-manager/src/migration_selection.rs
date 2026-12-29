//! Select the first migration bundle entry for an exact Sandbox.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("migration_selection_spec.rs");

// Rule — Return the least matching entry index, or no index when the bundle contains none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migration_entry_rule(ids@, requested, result)))]
pub fn migration_entry_index(ids: &[&str], requested: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ids.len(),
        forall |j: int| 0 <= j < index ==> (#[trigger] ids@[j])@ != requested@,
        decreases ids.len() - index
    ))]
    while index < ids.len() {
        if ids[index] == requested {
            return Some(index);
        }
        index += 1;
    }
    None
}
