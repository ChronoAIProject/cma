//! Persisted resource categories in the account erasure inventory.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum InventorySet {
    Sandboxes,
    Workspaces,
    Worktrees,
    Agents,
    Launches,
    Bindings,
    Triggers,
    Documents,
    AgentProfiles,
    WorkspaceProfiles,
    SandboxProfiles,
    Reports,
}
