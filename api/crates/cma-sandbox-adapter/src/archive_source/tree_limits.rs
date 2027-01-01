#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("tree_limits_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_DEPTH: usize = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_ENTRIES: usize = 200_000;

// Rule — Admit the archive root and all directories through the maximum depth.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_depth_rule(depth, allowed)))]
pub fn archive_depth_allowed(depth: usize) -> bool {
    depth <= MAX_DEPTH
}

// Rule — Append one entry only when the resulting archive stays within the entry limit.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures archive_entry_slot_rule(count, available)))]
pub fn archive_entry_slot_available(count: usize) -> bool {
    count < MAX_ENTRIES
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_walk_budget_rule(depth, count, allowed)))]
pub fn archive_walk_budget_allowed(depth: usize, count: usize) -> bool {
    archive_depth_allowed(depth) && archive_entry_slot_available(count)
}
