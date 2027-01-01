//! Decide how a retained Agent is written together with the operation of its Sandbox.

use cma_kit_mongo::guarded::{FenceCheck, PreemptionOutcome, TransitionOutcome};
use cma_sandbox_domain::lease::MajorOpKind;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — A change applies only to the Agent as it was read, at the revision for which it was prepared.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged =>
    requires same.requires((stored, read)) && one_comparison(same, stored, read),
    ensures agent_unchanged_rule(stored, read, expected_revision, revision, same, unchanged)
))]
pub fn agent_is_unchanged<A>(
    stored: &A,
    read: &A,
    expected_revision: u64,
    revision: u64,
    same: impl FnOnce(&A, &A) -> bool,
) -> bool {
    same(stored, read) && expected_revision == revision
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentPublicationKind {
    PauseAdmission,
    PauseCancellation,
    UpdateAdmission,
    Revive,
    UpdateTarget,
    UpdateRollback,
}

/// Rule — An admission parks an Agent that may not have a fence yet. Every other publication needs the positive fence that its admission stored.
#[cfg_attr(verus_keep_ghost, verus_spec(starts => ensures publication_start_rule(kind, stored_fence, starts)))]
pub fn publication_may_start(kind: AgentPublicationKind, stored_fence: Option<i64>) -> bool {
    match kind {
        AgentPublicationKind::PauseAdmission | AgentPublicationKind::UpdateAdmission => true,
        _ => match stored_fence {
            Some(fence) => fence > 0,
            None => false,
        },
    }
}

/// Rule — Only a Pause and an image update park Agents, each with its own publication.
#[cfg_attr(verus_keep_ghost, verus_spec(publication => ensures admission_publication_rule(kind, publication)))]
pub fn admission_publication(kind: MajorOpKind) -> Option<AgentPublicationKind> {
    match kind {
        MajorOpKind::PauseSandbox => Some(AgentPublicationKind::PauseAdmission),
        MajorOpKind::UpdateSandboxImage => Some(AgentPublicationKind::UpdateAdmission),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentChange<A> {
    Keep,
    Set(A),
    Clear,
}

/// Rule — A publication that says nothing about the receiver keeps its attachment. One that names a receiver stores it, and one without a receiver removes the old one.
#[cfg_attr(verus_keep_ghost, verus_spec(change => ensures attachment_change_rule(attachment, change)))]
pub fn attachment_change<A>(attachment: Option<Option<A>>) -> AttachmentChange<A> {
    match attachment {
        None => AttachmentChange::Keep,
        Some(Some(attachment)) => AttachmentChange::Set(attachment),
        Some(None) => AttachmentChange::Clear,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettledLease<L> {
    Open,
    Exact(L),
    Missing,
}

/// Rule — A write that settles the child operation is bound to the complete lease that was read. Without such a lease nothing is settled. Any other write is not bound to it.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures settled_lease_rule(marker, lease, bound)))]
pub fn settled_lease<M, L>(marker: Option<&M>, lease: Option<L>) -> SettledLease<L> {
    match (marker, lease) {
        (None, _) => SettledLease::Open,
        (Some(_), Some(lease)) => SettledLease::Exact(lease),
        (Some(_), None) => SettledLease::Missing,
    }
}

/// Rule — An Agent with log segments is published inside the transaction scope. An Agent without them is published after the scope was released.
#[cfg_attr(verus_keep_ghost, verus_spec(after => ensures publication_order_rule(segments, after)))]
pub fn publishes_after_scope<F>(segments: Option<F>) -> bool {
    match segments {
        Some(_) => false,
        None => true,
    }
}

/// Rule — A child is fenced only when the write applied exactly the fence that was planned for it.
#[cfg_attr(verus_keep_ghost, verus_spec(fenced => ensures child_fenced_rule(written, planned, fenced)))]
pub fn child_was_fenced(written: PreemptionOutcome, planned: u64) -> bool {
    match written {
        PreemptionOutcome::Applied { fence } => fence == planned,
        PreemptionOutcome::Superseded | PreemptionOutcome::StaleFence => false,
    }
}

/// Rule — Only an applied write lets the transaction go on. A stale fence and a changed Agent stop it.
#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures agent_write_rule(outcome, applied)))]
pub fn agent_write_applied(outcome: TransitionOutcome) -> bool {
    matches!(outcome, TransitionOutcome::Applied)
}

/// Rule — The attachment is cleared only when the write found exactly one Agent. Otherwise the fence must be read.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures attachment_write_rule(matched, outcome)))]
pub fn attachment_write(matched: u64) -> Option<TransitionOutcome> {
    if matched == 1 {
        Some(TransitionOutcome::Applied)
    } else {
        None
    }
}

/// Rule — A missed write under a newer fence is stale. Under the same fence, or without a live Agent, it was superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures attachment_miss_rule(fence, outcome)))]
pub fn attachment_miss(fence: FenceCheck) -> TransitionOutcome {
    match fence {
        FenceCheck::StaleFence => TransitionOutcome::StaleFence,
        FenceCheck::Current | FenceCheck::Superseded => TransitionOutcome::Superseded,
    }
}

/// Rule — An Agent without a lease is fenced only for the owner of the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures leaseless_owner_rule(stored, owner, owned)))]
pub fn leaseless_agent_is_owned(stored: Option<&str>, owner: &str) -> bool {
    match stored {
        Some(stored) => stored == owner,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaselessAgents {
    TooMany,
    Empty,
    Fence,
}

/// Rule — More Agents than a Sandbox may keep are refused as a whole. Without such an Agent there is nothing to fence.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures leaseless_agents_rule(count, capacity, next)))]
pub fn leaseless_agents(count: usize, capacity: u32) -> LeaselessAgents {
    if count > capacity as usize {
        LeaselessAgents::TooMany
    } else if count == 0 {
        LeaselessAgents::Empty
    } else {
        LeaselessAgents::Fence
    }
}
