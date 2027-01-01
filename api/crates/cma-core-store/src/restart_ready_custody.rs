//! Qualify the parent snapshot and retained runtime used for Restart Ready.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_ready_custody_spec.rs");

/// Observations from one publication snapshot, with its durable parent revisions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RestartParents<'a> {
    pub sandbox_status: &'a str,
    pub workspace_status: &'a str,
    pub worktree_status: &'a str,
    pub sandbox_revision: u64,
    pub workspace_revision: u64,
    pub worktree_revision: u64,
    pub has_operation: bool,
    pub has_checkpoint: bool,
    pub credential_delivered: bool,
}

/// Revisions provided by the authorized writer's existing parent read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RestartParentRevisions {
    pub sandbox: u64,
    pub workspace: u64,
    pub worktree: u64,
}

/// Check the parent snapshot before reading retained Home and the checkout after it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RestartReadyGuards {
    pub parent: bool,
    pub checkout: bool,
}

/// Qualify each part of the Restart Ready guard at its original evaluation point.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_ready_parents_result(current, observed, original_worktree, result)))]
pub fn restart_ready_parent_guards(
    current: RestartParents<'_>,
    observed: RestartParentRevisions,
    original_worktree: u64,
) -> RestartReadyGuards {
    RestartReadyGuards {
        parent: current.sandbox_revision == observed.sandbox
            && current.workspace_revision == observed.workspace
            && current.worktree_revision == observed.worktree
            && current.worktree_revision == original_worktree
            && current.sandbox_status == "active"
            && !current.has_operation
            && !current.has_checkpoint
            && current.credential_delivered,
        checkout: current.workspace_status == "ready" && current.worktree_status == "ready",
    }
}

/// Runtime identity recorded by the operation owning the retained conversation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedRuntime<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
}

/// Verify that the live Sandbox binding still represents the admitted runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures retained_runtime_binding_result(retained, sandbox, generation, boot, qualified)))]
pub fn retained_runtime_binding_matches(
    retained: RetainedRuntime<'_>,
    sandbox: &str,
    generation: Option<u64>,
    boot: Option<&str>,
) -> bool {
    retained.sandbox == sandbox
        && retained.generation > 0
        && !retained.boot.is_empty()
        && generation == Some(retained.generation)
        && matches!(boot, Some(value) if value == retained.boot)
}

/// Require the attachment codec to return the original Home identity.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures retained_runtime_home_result(expected, observed, qualified)))]
pub fn retained_runtime_home_matches(expected: &str, observed: Option<&str>) -> bool {
    matches!(observed, Some(home) if home == expected)
}

/// A Sandbox still runs the retained runtime only with its binding and its original Home. The Home is read only after the binding.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified =>
    requires retained_runtime_bound(retained, sandbox, generation, boot) ==> home.requires(()) && single_home_answer(home),
    ensures retained_runtime_result(retained, sandbox, generation, boot, home, qualified)
))]
pub fn retained_runtime_matches<H: FnOnce() -> bool>(
    retained: RetainedRuntime<'_>,
    sandbox: &str,
    generation: Option<u64>,
    boot: Option<&str>,
    home: H,
) -> bool {
    retained_runtime_binding_matches(retained, sandbox, generation, boot) && home()
}
