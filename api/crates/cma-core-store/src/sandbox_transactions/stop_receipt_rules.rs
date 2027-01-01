//! Decide whether the parents of an Agent are still the ones that answered its Stop.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stop_receipt_rules_spec.rs");

/// The revisions of the three parents of an Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StopParentRevisions {
    pub sandbox: u64,
    pub workspace: u64,
    pub worktree: u64,
}

// Rule — The Agent, its three parents and its runtime are still the ones that answered the Stop. The runtime is compared last.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires runtime.requires(()), single_stop_answer(runtime),
    ensures stop_parents_kept_rule(same_agent, current, observed, runtime, kept),
))]
pub fn stop_parents_kept<F: FnOnce() -> bool>(
    same_agent: bool,
    current: StopParentRevisions,
    observed: StopParentRevisions,
    runtime: F,
) -> bool {
    same_agent
        && current.sandbox == observed.sandbox
        && current.workspace == observed.workspace
        && current.worktree == observed.worktree
        && runtime()
}
