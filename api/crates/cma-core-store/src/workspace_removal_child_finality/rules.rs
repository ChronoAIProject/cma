//! Select the finality required by a persisted Workspace removal victim.

use cma_operation_runner::removal::{removal_child_is_settled, ChildDeleteState};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChildDeletePath {
    Refuse,
    Numbered,
    Historical,
}

/// Projected status and backlink from the Worktree selected by the caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ChildWorktree<'a> {
    pub removed: bool,
    pub agent: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_delete_path_rule(agent, worktree, operation_is_null, settled_marker, finality_marker, result)))]
pub fn child_delete_path(
    agent: &str,
    worktree: Option<ChildWorktree<'_>>,
    operation_is_null: Option<bool>,
    settled_marker: bool,
    finality_marker: bool,
) -> ChildDeletePath {
    let Some(ChildWorktree {
        removed: true,
        agent: Some(worktree_agent),
    }) = worktree
    else {
        return ChildDeletePath::Refuse;
    };
    if worktree_agent != agent {
        return ChildDeletePath::Refuse;
    }
    if matches!(operation_is_null, Some(false)) || settled_marker || finality_marker {
        ChildDeletePath::Numbered
    } else {
        ChildDeletePath::Historical
    }
}

/// An absent pending field and a stored BSON false both permit historical Delete.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_child_delete_rule(deleted_at, pending, result)))]
pub fn historical_child_delete(deleted_at: Option<u64>, pending: Option<Option<bool>>) -> bool {
    deleted_at.is_some() && matches!(pending, None | Some(Some(false)))
}

// Rule — Only a settled Deleted Agent and its removed linked Worktree can
// supply finality. A numbered marker never falls back to historical evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    qualified_child_delete_path_result(settlement, agent, worktree, operation_is_null, settled_marker, finality_marker, result),
))]
pub fn qualified_child_delete_path(
    settlement: ChildDeleteState,
    agent: &str,
    worktree: Option<ChildWorktree<'_>>,
    operation_is_null: Option<bool>,
    settled_marker: bool,
    finality_marker: bool,
) -> ChildDeletePath {
    if !removal_child_is_settled(settlement) {
        return ChildDeletePath::Refuse;
    }
    child_delete_path(
        agent,
        worktree,
        operation_is_null,
        settled_marker,
        finality_marker,
    )
}

// Rule — A refused child reads no evidence. Both accepted routes use the
// single answer from their corresponding original-row evidence reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires child_evidence_answers(route, read),
    ensures child_evidence_result(route, read, result),
))]
pub fn child_evidence<F: FnOnce(ChildDeletePath) -> bool>(route: ChildDeletePath, read: F) -> bool {
    match route {
        ChildDeletePath::Refuse => false,
        ChildDeletePath::Numbered | ChildDeletePath::Historical => read(route),
    }
}
