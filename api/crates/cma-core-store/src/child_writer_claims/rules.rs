//! Decide when a runtime writer may take an Agent, what its claim locks and what proves it.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A claim writes exactly the next revision of the Agent that it observed.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures claim_revision_rule(observed, claimed, next)))]
pub fn claim_is_next(observed: u64, claimed: u64) -> bool {
    observed < u64::MAX && claimed == observed + 1
}

/// The Sandbox of the claimed Agent as the transaction reads it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimParent<'a> {
    pub owner: &'a str,
    pub agent_owner: &'a str,
    /// Its retirement archive is not verified yet.
    pub archive_pending: bool,
    /// A checkpoint of it is being captured.
    pub captured: bool,
    pub status: SandboxStatus,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParentAnswer {
    /// The Sandbox belongs to another owner.
    NotFound,
    /// No writer may start now.
    Hold,
    Admit,
}

// Rule — A writer needs the Sandbox of its own owner, outside its archive, its capture and its rotation.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures claim_parent_rule(parent, answer)))]
pub fn parent_answer(parent: ClaimParent<'_>) -> ParentAnswer {
    if parent.owner != parent.agent_owner {
        ParentAnswer::NotFound
    } else if parent.archive_pending
        || parent.captured
        || matches!(parent.status, SandboxStatus::Rotating)
    {
        ParentAnswer::Hold
    } else {
        ParentAnswer::Admit
    }
}

/// The stored Agent beside the claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimedHead {
    pub revision: u64,
    pub observed_revision: u64,
    pub sequence: u64,
    pub claimed_sequence: u64,
}

// Rule — A claim takes the Agent only as it was observed, at its last log sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures claim_child_rule(head, current)))]
pub fn child_is_current(head: ClaimedHead) -> bool {
    head.revision == head.observed_revision && head.sequence == head.claimed_sequence
}

/// The marker of a parked inspection beside the operation of the same row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct InspectionMarker<'a> {
    pub operation: Option<&'a str>,
    pub parked_operation: Option<&'a str>,
    pub fence: Option<i64>,
    pub parked_fence: Option<i64>,
    pub confirmed: bool,
}

// Rule — An unconfirmed inspection holds the exact numbered operation that it was parked for.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures claim_inspection_rule(marker, held)))]
pub fn inspection_is_held(marker: InspectionMarker<'_>) -> bool {
    let same_operation = match (marker.operation, marker.parked_operation) {
        (Some(operation), Some(parked)) => operation == parked,
        _ => false,
    };
    let same_fence = match (marker.fence, marker.parked_fence) {
        (Some(fence), Some(parked)) => fence == parked,
        _ => false,
    };
    same_operation && same_fence && !marker.confirmed
}

/// How the attempts of a claim ended, and the Agent that they were for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ExhaustedClaim {
    /// The application waits for the parent of a claim.
    pub waits_for_parent: bool,
    /// Every attempt failed on the fence of the parent.
    pub only_parent_conflicts: bool,
    pub status: AgentStatus,
    /// The Agent has no effect in any runtime.
    pub untouched: bool,
    /// Its current operation.
    pub operation: Option<(MajorOpKind, OpExecPhase)>,
}

// Rule — Only the untouched start of an Agent waits for its parent, and only after conflicts on the parent alone.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures claim_exhausted_rule(claim, waits)))]
pub fn start_waits_for_parent(claim: ExhaustedClaim) -> bool {
    claim.waits_for_parent
        && claim.only_parent_conflicts
        && matches!(claim.status, AgentStatus::Starting)
        && claim.untouched
        && matches!(
            claim.operation,
            Some((MajorOpKind::StartAgent, OpExecPhase::Executing))
        )
}

/// What the claim requires of the marker of a pending log adoption.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdoptionCondition<T> {
    /// No condition.
    Free,
    /// The row still has the marker that was read.
    Same(T),
    /// The row still has no marker.
    Absent,
}

// Rule — A step that may be adopted keeps the adoption marker as it was read.
#[cfg_attr(verus_keep_ghost, verus_spec(condition => ensures claim_adoption_rule(pending, marker, condition)))]
pub fn adoption_condition<T>(pending: bool, marker: Option<T>) -> AdoptionCondition<T> {
    if !pending {
        return AdoptionCondition::Free;
    }
    match marker {
        Some(marker) => AdoptionCondition::Same(marker),
        None => AdoptionCondition::Absent,
    }
}

/// One condition on the Agent row beside those of its envelope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaimTerm {
    LastSequence,
    Title,
    /// The row has no field of this name.
    Absent(&'static str),
}

// Rule — Every term reads the stored field that it names.
#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures claim_path_rule(term, path)))]
pub fn claim_term_path(term: ClaimTerm) -> &'static str {
    match term {
        ClaimTerm::LastSequence => "last_seq",
        ClaimTerm::Title => "record.title",
        ClaimTerm::Absent(field) => field,
    }
}

// Rule — An Agent is claimed at its log head and title, and never while one of the two cleanups holds it.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures claim_terms_rule(terms)))]
pub fn child_claim_terms() -> [ClaimTerm; 4] {
    [
        ClaimTerm::Absent("channel_reuse_cleanup_execution"),
        ClaimTerm::Absent("owned_workspace_cleanup_admission_v1"),
        ClaimTerm::LastSequence,
        ClaimTerm::Title,
    ]
}

// Rule — A retry-hint read is requested for the observed Agent only while hints are enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_retry_hint_agent_rule(enabled, agent, result)))]
pub fn claim_retry_hint_agent<T>(enabled: bool, agent: T) -> Option<T> {
    if enabled {
        Some(agent)
    } else {
        None
    }
}

// Rule — Evaluate a present observation against the same Agent and parent. An absent row supplies no hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_retry_hint_evidence_rule(observed, agent, parent, result)))]
pub fn claim_retry_hint_evidence<T, A, P>(
    observed: Option<T>,
    agent: A,
    parent: P,
) -> Option<(T, A, P)> {
    match observed {
        Some(value) => Some((value, agent, parent)),
        None => None,
    }
}
