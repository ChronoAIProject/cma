//! Which live resources belong to an archived Sandbox.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::lineage_rules::LINEAGE_LIMIT;

#[cfg(verus_keep_ghost)]
include!("selection_rules_spec.rs");

/// A kind of live resource, in the order of its dependencies.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Workspace,
    Worktree,
    Agent,
}

// Rule — Every kind of live resource has its own collection.
#[cfg_attr(verus_keep_ghost, verus_spec(collection =>
    ensures archive_resource_collection_rule(kind, collection)
))]
pub fn archive_resource_collection(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::Workspace => "workspaces",
        ResourceKind::Worktree => "worktrees",
        ResourceKind::Agent => "agents",
    }
}

// Rule — One found row refuses the archive.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures archive_absence_rule(found, allowed)
))]
pub fn archive_rows_absent(found: bool) -> bool {
    !found
}

// Rule — A live resource joins once, in its own Sandbox, below resources that joined before, and within the limit.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures archive_resource_rule(own, workspace, worktree, new, identities, accepted)
))]
pub fn archive_resource_accepted(
    own: bool,
    workspace: Option<bool>,
    worktree: Option<bool>,
    new: bool,
    identities: usize,
) -> bool {
    let workspace = match workspace {
        Some(joined) => joined,
        None => true,
    };
    let worktree = match worktree {
        Some(joined) => joined,
        None => true,
    };
    own && workspace && worktree && new && identities <= LINEAGE_LIMIT
}

// Rule — A quarantined log is not complete. Its Agent refuses the archive.
#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    ensures archive_agent_log_rule(quarantined, complete)
))]
pub fn archive_agent_log_open(quarantined: bool) -> bool {
    !quarantined
}
