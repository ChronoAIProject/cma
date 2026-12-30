//! Worktree revision, page, and mirror checks shared by the Mongo operations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worktree_initial_revision(revision, allowed)))]
pub fn permits_create(revision: u64) -> bool {
    revision == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worktree_next_revision(expected, revision, allowed)))]
pub fn permits_save(expected: u64, revision: u64) -> bool {
    match expected.checked_add(1) {
        Some(next) => revision == next,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures worktree_page_lookahead(requested, maximum, limit)))]
pub fn page_read_limit(requested: u16, maximum: u16) -> Option<i64> {
    if requested == 0 || requested > maximum {
        return None;
    }
    Some(requested as i64 + 1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorktreeMirrors<T> {
    pub id: T,
    pub workspace: T,
    pub sandbox: T,
    pub owner: T,
    pub name: T,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worktree_textual_mirrors(stored, value, matches)))]
pub fn textual_mirrors_match(
    stored: WorktreeMirrors<Option<&str>>,
    value: WorktreeMirrors<&str>,
) -> bool {
    matches!(stored.id, Some(id) if id == value.id)
        && matches!(stored.workspace, Some(workspace) if workspace == value.workspace)
        && matches!(stored.sandbox, Some(sandbox) if sandbox == value.sandbox)
        && matches!(stored.owner, Some(owner) if owner == value.owner)
        && matches!(stored.name, Some(name) if name == value.name)
}
