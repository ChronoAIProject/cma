//! Select the first migration bundle entry for an exact Sandbox.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("migration_selection_spec.rs");

// Rule — Select the first exact Sandbox entry and its own observation reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migration_entry_rule(entries@, requested, result)))]
pub fn select_migration_entry<'a>(
    entries: &[(&str, Option<&'a str>)],
    requested: &str,
) -> Option<(usize, Option<&'a str>)> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries.len(),
        forall |j: int| 0 <= j < index ==> (#[trigger] entries@[j]).0@ != requested@,
        decreases entries.len() - index
    ))]
    while index < entries.len() {
        let (id, reference) = entries[index];
        if id == requested {
            return Some((index, reference));
        }
        index += 1;
    }
    None
}
