//! Decide whether one retained connection may retry and when its park is settled.
use crate::agent_inspection_park::rules::{same_stored, ParkPair};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Why one retained connection was not retried, as the retry marker stores it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub enum ConnectionRetryRefusal {
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "agent_runtime_unavailable"))]
    RuntimeUnavailable,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "agent_parent_not_ready"))]
    ParentNotReady,
}

/// The complete content-free identity of one connection recovery candidate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetryCandidate<'a> {
    pub agent: &'a str,
    pub sandbox: &'a str,
    pub conversation: &'a str,
    pub runtime_generation: u64,
    pub revision: u64,
    pub recovery_eligible: bool,
    pub active_work: bool,
    pub guidance_revision: u64,
    pub context_eligible: bool,
}

/// The stored parent names of one Agent and of the rows that it names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetryLineage<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub sandbox_owner: &'a str,
    pub workspace: &'a str,
    pub workspace_owner: &'a str,
    pub workspace_sandbox: &'a str,
    pub worktree_owner: &'a str,
    pub worktree_sandbox: &'a str,
    pub worktree_workspace: &'a str,
    pub worktree_agent: Option<&'a str>,
}

/// The five revisions that one retry observation binds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetryRevisions {
    pub agent: u64,
    pub command_generation: u64,
    pub sandbox: u64,
    pub workspace: u64,
    pub worktree: u64,
}

/// One stored retry marker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredRetry<'a> {
    pub class: &'a str,
    pub revisions: RetryRevisions,
    pub attempts: u32,
    pub repeats: u32,
    pub until: Option<u64>,
}

/// The counters and the first delay, in seconds, of the next marker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryStep {
    pub attempts: u32,
    pub repeats: u32,
    pub base: u64,
}

/// What the stored rows say about a retained receiver inspection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedObservation {
    Captured,
    Absent,
    Corrupt,
}

/// The exact owner that admitted, or refused, one recovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetryOwner<'a> {
    pub agent: &'a str,
    pub instance: &'a str,
    pub epoch: u64,
    pub protocol: u32,
}

/// How a guarded write names one captured field.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapturedField {
    SameValue,
    StillAbsent,
}

/// The stored type and the open range of a parent fence that one write may still advance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ParentFenceRange {
    pub stored_type: &'static str,
    pub from: i64,
    pub below: i64,
}

// Rule — An execution owner may retry only its own Agent; without an owner the read is allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_owner_rule(owner, agent, result)))]
pub fn retry_owner_accepted(owner: Option<&str>, agent: &str) -> bool {
    match owner {
        Some(owner) => owner == agent,
        None => true,
    }
}

// Rule — Only the same eligible candidate of an Agent that is not deleted is still current.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_candidate_rule(deleted, current, expected, result)))]
pub fn retry_candidate_current(
    deleted: bool,
    current: Option<RetryCandidate<'_>>,
    expected: &RetryCandidate<'_>,
) -> bool {
    match current {
        Some(current) => {
            !deleted
                && current.recovery_eligible
                && expected.recovery_eligible
                && current.agent == expected.agent
                && current.sandbox == expected.sandbox
                && current.conversation == expected.conversation
                && current.runtime_generation == expected.runtime_generation
                && current.revision == expected.revision
                && current.active_work == expected.active_work
                && current.guidance_revision == expected.guidance_revision
                && current.context_eligible == expected.context_eligible
        }
        None => false,
    }
}

// Rule — Every parent belongs to the same owner and names the parents above it and this Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_lineage_rule(lineage, result)))]
pub fn retry_lineage_intact(lineage: &RetryLineage<'_>) -> bool {
    lineage.sandbox_owner == lineage.owner
        && lineage.workspace_owner == lineage.owner
        && lineage.workspace_sandbox == lineage.sandbox
        && lineage.worktree_owner == lineage.owner
        && lineage.worktree_sandbox == lineage.sandbox
        && lineage.worktree_workspace == lineage.workspace
        && lineage.worktree_agent == Some(lineage.agent)
}

// Rule — A retry reads the receiver only under an active Sandbox with a ready Workspace and Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_parents_rule(sandbox, workspace, worktree, result)))]
pub fn retry_parents_ready(
    sandbox: SandboxStatus,
    workspace: WorkspaceStatus,
    worktree: WorktreeStatus,
) -> bool {
    matches!(sandbox, SandboxStatus::Active)
        && matches!(workspace, WorkspaceStatus::Ready)
        && matches!(worktree, WorktreeStatus::Ready)
}

// Rule — A marker describes this observation only when all five revisions are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_revisions_rule(stored, observed, result)))]
pub fn same_observation(stored: &RetryRevisions, observed: &RetryRevisions) -> bool {
    stored.agent == observed.agent
        && stored.command_generation == observed.command_generation
        && stored.sandbox == observed.sandbox
        && stored.workspace == observed.workspace
        && stored.worktree == observed.worktree
}

// Rule — A marker of the same observation holds until its time, which is at most 300 seconds away. The answer is that time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_held_rule(stored, observed, now, result)))]
pub fn retry_held_until(
    stored: Option<StoredRetry<'_>>,
    observed: &RetryRevisions,
    now: u64,
) -> Option<u64> {
    match stored {
        Some(stored) => match stored.until {
            Some(until) => {
                if same_observation(&stored.revisions, observed)
                    && until > now
                    && until - now <= 300
                {
                    Some(until)
                } else {
                    None
                }
            }
            None => None,
        },
        None => None,
    }
}

// Rule — The same refusal of the same observation counts on; every other refusal starts again.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_step_rule(stored, class, observed, base, result)))]
pub fn retry_step(
    stored: Option<StoredRetry<'_>>,
    class: &str,
    observed: &RetryRevisions,
    base: u64,
) -> RetryStep {
    let base = if base < 1 {
        1
    } else if base > 300 {
        300
    } else {
        base
    };
    match stored {
        Some(stored) if stored.class == class && same_observation(&stored.revisions, observed) => {
            RetryStep {
                attempts: if stored.attempts < u32::MAX {
                    stored.attempts + 1
                } else {
                    u32::MAX
                },
                repeats: if stored.repeats < 4 {
                    stored.repeats + 1
                } else {
                    4
                },
                base,
            }
        }
        _ => RetryStep {
            attempts: 1,
            repeats: 0,
            base,
        },
    }
}

// Rule — A retained inspection exists only with parking enabled and no admitted operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_inspection_rule(parking, operation, result)))]
pub fn retained_inspection_applies(parking: bool, operation: bool) -> bool {
    parking && !operation
}

// Rule — A settled connection and a bound runtime are both needed; a park without them is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_observation_rule(connection, runtime, park, result)))]
pub fn retained_observation(connection: bool, runtime: bool, park: bool) -> RetainedObservation {
    if connection && runtime {
        RetainedObservation::Captured
    } else if park {
        RetainedObservation::Corrupt
    } else {
        RetainedObservation::Absent
    }
}

/// The stored park read after a refused confirmation, beside the accepted review and the last try.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequeuedReview<'a, T> {
    pub retry: bool,
    /// The stored park without its retry.
    pub review: &'a T,
    pub accepted: &'a T,
    /// The stored park as read.
    pub requeued: &'a T,
    pub tried: &'a T,
}

// Rule — Confirm again only the accepted review that the operator requeued since the last try.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        crate::rules::answers_once_each(equal),
    ensures requeued_review_rule(park, equal, result),
))]
pub fn requeued_review_continues<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    park: &RequeuedReview<'a, T>,
    equal: F,
) -> bool {
    let accepted = equal(park.review, park.accepted);
    let tried = equal(park.requeued, park.tried);
    park.retry && accepted && !tried
}

/// One decoded park with the two documents that name its custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedReview<'a, T> {
    pub id: u128,
    pub connection: Option<&'a T>,
    pub binding: &'a T,
    pub confirmed: bool,
}

/// What the park field of one Agent row holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum StoredPark<T> {
    Missing,
    Document(T),
    /// Any other stored value, null included.
    Other,
}

/// How a refused confirmation goes on after it has read the park again.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ParkReadback<T> {
    /// The park is gone, so nothing is left to confirm.
    Settled,
    Compare(T),
    Corrupt,
}

// Rule — Only a missing park settles a refused confirmation. A stored document is compared, and every other value is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_readback_rule(stored, result)))]
pub fn park_readback<T>(stored: StoredPark<T>) -> ParkReadback<T> {
    match stored {
        StoredPark::Missing => ParkReadback::Settled,
        StoredPark::Document(park) => ParkReadback::Compare(park),
        StoredPark::Other => ParkReadback::Corrupt,
    }
}

// Rule — A refused confirmation is settled by another park or by this park already confirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        crate::rules::answers_once_each(equal),
    ensures retained_settled_rule(current, expected, equal, result),
))]
pub fn retained_review_settled<'a, T, F: Copy + Fn(&'a T, &'a T) -> bool>(
    current: &RetainedReview<'a, T>,
    expected: &RetainedReview<'a, T>,
    equal: F,
) -> bool {
    let connections = ParkPair {
        stored: current.connection,
        current: expected.connection,
    };
    let connection = same_stored(&connections, equal);
    let binding = equal(current.binding, expected.binding);
    current.id != expected.id || (connection && binding && current.confirmed)
}

// Rule — Only the exact owner that admitted the recovery may park its refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refusal_owner_rule(admitted, refused, result)))]
pub fn refusal_owner_matches(admitted: &RetryOwner<'_>, refused: &RetryOwner<'_>) -> bool {
    admitted.agent == refused.agent
        && admitted.instance == refused.instance
        && admitted.epoch == refused.epoch
        && admitted.protocol == refused.protocol
}

// Rule — Clear the retry marker whenever the observation captured a value, whatever that value is.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_clear_rule(prior, result)))]
pub fn marker_cleared<T>(prior: Option<&T>) -> bool {
    prior.is_some()
}

// Rule — An unknown commit succeeded only when its named result is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unknown_retry_rule(named, stored, result)))]
pub fn unknown_retry_committed(named: bool, stored: bool) -> bool {
    named && stored
}

// Rule — A captured value must be the same; a captured absence must still be absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures captured_field_rule(present, result)))]
pub fn captured_field(present: bool) -> CapturedField {
    if present {
        CapturedField::SameValue
    } else {
        CapturedField::StillAbsent
    }
}

// Rule — A parent fence is a nonnegative long that one more write can still advance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_fence_range_rule(result)))]
pub fn parent_fence_range() -> ParentFenceRange {
    ParentFenceRange {
        stored_type: "long",
        from: 0,
        below: i64::MAX,
    }
}

// Rule — Every refusal has the name under which the retry marker stores it.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures connection_refusal_name_rule(refusal, name)))]
pub fn connection_refusal_name(refusal: ConnectionRetryRefusal) -> &'static str {
    match refusal {
        ConnectionRetryRefusal::RuntimeUnavailable => "agent_runtime_unavailable",
        ConnectionRetryRefusal::ParentNotReady => "agent_parent_not_ready",
    }
}
