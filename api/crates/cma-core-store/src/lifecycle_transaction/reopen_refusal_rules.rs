//! Decide whether a refused Agent reopen still describes the stored state.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("reopen_refusal_rules_spec.rs");

/// Rule — An owner counts only for its own Agent and only with a started epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures refusal_owner_named_rule(owner_agent, refused_agent, epoch, named)))]
pub fn refusal_owner_named(owner_agent: &str, refused_agent: &str, epoch: u64) -> bool {
    owner_agent == refused_agent && epoch != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalOwnerFence {
    Fence,
    Unowned,
    Stale,
}

/// Rule — A store that records owners fences a named owner. A store without owners accepts only a refusal without an owner. Everything else is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures refusal_owner_fence_rule(records_owners, named, fence)))]
pub fn refusal_owner_fence(records_owners: bool, named: Option<bool>) -> RefusalOwnerFence {
    match (records_owners, named) {
        (true, Some(true)) => RefusalOwnerFence::Fence,
        (false, None) => RefusalOwnerFence::Unowned,
        _ => RefusalOwnerFence::Stale,
    }
}

/// Rule — A refusal holds only while the Agent keeps its Sandbox and its revision.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged => ensures refused_agent_unchanged_rule(stored_sandbox, sandbox, stored_revision, revision, unchanged)))]
pub fn refused_agent_unchanged(
    stored_sandbox: &str,
    sandbox: &str,
    stored_revision: u64,
    revision: u64,
) -> bool {
    stored_sandbox == sandbox && stored_revision == revision
}
