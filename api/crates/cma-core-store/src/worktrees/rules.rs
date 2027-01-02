//! Worktree revision, page, and mirror checks shared by the Mongo operations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — The row's identity is fixed outside the replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures worktree_retained_identity_rule(field)))]
pub fn worktree_retained_identity() -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("_id"); }
    "_id"
}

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

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worktree_metadata_mirrors(stored_status, status, stored_revision, revision, matches)))]
pub fn metadata_mirrors_match(
    stored_status: Option<&str>,
    status: &str,
    stored_revision: Option<i64>,
    revision: i64,
) -> bool {
    matches!(stored_status, Some(stored) if stored == status) && stored_revision == Some(revision)
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures worktree_cas_acknowledgment(matched_count, matched)))]
pub fn cas_matched_one(matched_count: u64) -> bool {
    matched_count == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeMiss {
    Missing,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_spec(miss => ensures worktree_cas_miss(retained, miss)))]
pub fn classify_unmatched_write<E>(retained: Option<Result<(), E>>) -> Result<WorktreeMiss, E> {
    match retained {
        None => Ok(WorktreeMiss::Missing),
        Some(Ok(())) => Ok(WorktreeMiss::Conflict),
        Some(Err(error)) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures worktree_page_continuation(items@, requested, page.0@, page.1)))]
pub fn finish_page<T>(items: Vec<T>, requested: u16) -> (Vec<T>, Option<usize>) {
    let mut items = items;
    let continuation = if items.len() > requested as usize {
        items.pop();
        items.len().checked_sub(1)
    } else {
        None
    };
    (items, continuation)
}

/// The stored status and revision beside the text mirrors of one row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorktreeState<S, R> {
    pub status: S,
    pub revision: R,
}

// Rule — A row belongs to its aggregate only when all text mirrors, the status and the revision agree.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures worktree_record_mirrors(stored, value, stored_state, state, matches),
))]
pub fn record_mirrors_match(
    stored: WorktreeMirrors<Option<&str>>,
    value: WorktreeMirrors<&str>,
    stored_state: WorktreeState<Option<&str>, Option<i64>>,
    state: WorktreeState<&str, i64>,
) -> bool {
    textual_mirrors_match(stored, value)
        && metadata_mirrors_match(
            stored_state.status,
            state.status,
            stored_state.revision,
            state.revision,
        )
}

/// Row field and value that select one Worktree.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorktreeLookup<'a> {
    pub field: &'static str,
    pub id: &'a str,
}

// Rule — A Worktree is read by exactly its requested identity.
#[cfg_attr(verus_keep_ghost, verus_spec(lookup => ensures worktree_lookup_rule(id, lookup)))]
pub fn worktree_lookup(id: &str) -> WorktreeLookup<'_> {
    WorktreeLookup { field: "_id", id }
}
