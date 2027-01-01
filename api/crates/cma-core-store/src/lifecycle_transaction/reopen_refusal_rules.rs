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

/// The recorded owner of a refused Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RefusalOwner<'a> {
    pub agent: &'a str,
    pub member: &'a str,
    pub epoch: u64,
}

/// Rule — Only a named owner of this Agent on a separate member needs an admission, and only while this session has none.
#[cfg_attr(verus_keep_ghost, verus_spec(needed =>
    requires owner matches Some(owner) ==> crate::rules::answers_one_result_to(separate, owner.member)
        && (member_separate(separate, owner.member) ==> crate::rules::answers_one_result_to(admitted, owner.member)),
    ensures refusal_member_needed_rule(owner, refused_agent, separate, admitted, needed)
))]
pub fn refusal_member_needed<'a>(
    owner: Option<RefusalOwner<'a>>,
    refused_agent: &str,
    separate: impl FnOnce(&'a str) -> bool,
    admitted: impl FnOnce(&'a str) -> bool,
) -> Option<&'a str> {
    let owner = owner?;
    if !refusal_owner_named(owner.agent, refused_agent, owner.epoch) {
        return None;
    }
    if separate(owner.member) && !admitted(owner.member) {
        Some(owner.member)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalLane<L, R> {
    Unrecorded,
    Hold(R, L),
    Stale,
}

/// Rule — A store with release lanes holds the captured release only when its version in the managed lane is the target of the admitted update.
#[cfg_attr(verus_keep_ghost, verus_spec(lane =>
    requires captured is Some && managed is Some ==> crate::rules::answers_one_result_for(version, managed->0, captured->0),
    ensures refusal_lane_rule(records_lanes, captured, managed, version, target, lane)
))]
pub fn refusal_lane<'a, L: Copy, R: Copy>(
    records_lanes: bool,
    captured: Option<R>,
    managed: Option<L>,
    version: impl FnOnce(L, R) -> Option<&'a str>,
    target: Option<&str>,
) -> RefusalLane<L, R> {
    if !records_lanes {
        return RefusalLane::Unrecorded;
    }
    let (Some(captured), Some(managed)) = (captured, managed) else {
        return RefusalLane::Stale;
    };
    match (version(managed, captured), target) {
        (Some(active), Some(target)) if active == target => RefusalLane::Hold(captured, managed),
        _ => RefusalLane::Stale,
    }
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

/// Rule — The Agent keeps exactly the checkpoint that it was refused with, or none on both sides.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires stored is Some && refused is Some ==> crate::rules::answers_one_result_for(same, stored->0, refused->0),
    ensures refused_checkpoint_kept_rule(stored, refused, same, kept)
))]
pub fn refused_checkpoint_kept<T>(
    stored: Option<T>,
    refused: Option<T>,
    same: impl FnOnce(T, T) -> bool,
) -> bool {
    match (stored, refused) {
        (Some(stored), Some(refused)) => same(stored, refused),
        (None, None) => true,
        _ => false,
    }
}
