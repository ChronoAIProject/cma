//! Retained evidence for a numbered Workspace operation.

use crate::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Numbered custody and the evidence that a later owner must retain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone)]
pub struct WorkspaceEffect<Target, Agent, Worktree, DirectoryRemoval> {
    pub lease: ActiveOpLease,
    pub originating_fence: u64,
    pub discarded_initialization: Option<(String, u64)>,
    pub target: Option<Target>,
    pub agents: Vec<Agent>,
    pub worktrees: Vec<Worktree>,
    pub directory_removal: Option<DirectoryRemoval>,
}
