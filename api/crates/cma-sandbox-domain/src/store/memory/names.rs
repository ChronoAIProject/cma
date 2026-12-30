#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("names_spec.rs");

/// A list contains only the records of the selected parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_parent_rule(stored, requested, result)))]
pub fn store_parent_matches(stored: &str, requested: &str) -> bool {
    stored == requested
}

/// A removed Workspace releases its name within the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_workspace_name_rule(parent, name, requested_parent, requested_name, removed, result)))]
pub fn workspace_name_occupied(
    parent: &str,
    name: &str,
    requested_parent: &str,
    requested_name: &str,
    removed: bool,
) -> bool {
    store_parent_matches(parent, requested_parent) && name == requested_name && !removed
}

/// Every retained Worktree reserves its name within the Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_worktree_name_rule(parent, name, requested_parent, requested_name, result)))]
pub fn worktree_name_occupied(
    parent: &str,
    name: &str,
    requested_parent: &str,
    requested_name: &str,
) -> bool {
    store_parent_matches(parent, requested_parent) && name == requested_name
}
