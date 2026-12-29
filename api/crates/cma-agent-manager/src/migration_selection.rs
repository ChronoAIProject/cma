//! Configuration and entry decisions for runtime migration.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("migration_selection_spec.rs");

// Rule — Activation requires both publication paths. A disabled configuration may supply both or neither.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migration_publication_rule(enabled, has_policy, has_bundle, result)))]
pub fn migration_publication_refusal(
    enabled: bool,
    has_policy: bool,
    has_bundle: bool,
) -> Option<&'static str> {
    if enabled && (!has_policy || !has_bundle) {
        Some("runtime migration activation requires policy and bundle publication paths")
    } else if has_policy != has_bundle {
        Some("runtime migration policy and bundle paths must be configured together")
    } else {
        None
    }
}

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
