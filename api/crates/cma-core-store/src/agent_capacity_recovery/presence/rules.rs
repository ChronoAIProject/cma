//! Find one collection among the listed names.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A collection is listed only under its exact name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_collection_listed_rule(names, wanted, result)))]
pub fn collection_listed(names: &[&str], wanted: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] names@[i])@ != wanted@,
        decreases names.len() - index
    ))]
    while index < names.len() {
        if names[index] == wanted {
            return true;
        }
        index += 1;
    }
    false
}
