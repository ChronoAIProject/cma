//! Which first row proves the origin of a retained Agent.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How the first row of a retained log stands to its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReopenLineage {
    Exact,
    Missing,
    Differs,
}

/// Rule — A reopen is bound only to a creation row that names the Agent's own Workspace and first Worktree. A log without a first row is a conflict, and any other first row is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(lineage => ensures reopen_lineage_rule(first, workspace, worktree, lineage)))]
pub fn reopen_lineage(
    first: Option<Option<(&str, &str)>>,
    workspace: &str,
    worktree: &str,
) -> ReopenLineage {
    let created = match first {
        None => return ReopenLineage::Missing,
        Some(created) => created,
    };
    match created {
        Some((in_workspace, in_worktree)) => {
            if in_workspace == workspace && in_worktree == worktree {
                ReopenLineage::Exact
            } else {
                ReopenLineage::Differs
            }
        }
        None => ReopenLineage::Differs,
    }
}
