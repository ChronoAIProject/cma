//! Compare observed and held file identities.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("held_storage_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_file_rule(original, current, same)))]
pub fn same_held_file(original: (u64, u64), current: (u64, u64)) -> bool {
    original.0 == current.0 && original.1 == current.1
}
