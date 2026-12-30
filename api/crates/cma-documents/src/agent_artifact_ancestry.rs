//! Require all retained Agent artifact ancestry before binding.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_ancestry_spec.rs");

/// Bind the three original ancestors or refuse an incomplete snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures complete_artifact_ancestry_result(agent, workspace, worktree, result)))]
pub fn complete_artifact_ancestry<A, W, T>(
    agent: Option<A>,
    workspace: Option<W>,
    worktree: Option<T>,
) -> Option<(A, W, T)> {
    Some((agent?, workspace?, worktree?))
}
