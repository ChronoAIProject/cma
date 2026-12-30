#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — An explicitly empty owner scope has no candidates. Unscoped pickup still reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pickup_scope_rule(owner_count, result)))]
pub fn has_candidates(owner_count: Option<usize>) -> bool {
    owner_count != Some(0)
}

// Rule — Only the row filling the requested page publishes a continuation coordinate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pickup_cursor_rule(already_scanned, limit, result)))]
pub fn closes_page(already_scanned: usize, limit: u16) -> bool {
    limit != 0 && already_scanned == (limit - 1) as usize
}

// Rule — A validated pickup requires both its own command and its own lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pickup_evidence_rule(command, lane, result)))]
pub fn evidence<C, L>(command: Option<C>, lane: Option<L>) -> Option<(C, L)> {
    match (command, lane) {
        (Some(command), Some(lane)) => Some((command, lane)),
        _ => None,
    }
}
