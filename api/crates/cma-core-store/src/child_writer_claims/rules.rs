//! Decide when a runtime writer may take an Agent, what its claim locks and what proves it.

#[cfg(verus_keep_ghost)]
use crate::workspaces::rules::{cell_matches, StoredCell};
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
pub struct ClaimParent {
    pub same_owner: bool,
    /// Its retirement archive is not verified yet.
    pub archive_pending: bool,
    /// A checkpoint of it is being captured.
    pub captured: bool,
    pub rotating: bool,
    /// The connection of this Agent has been restored after a new runtime.
    pub restored: bool,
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
pub fn parent_answer(parent: ClaimParent) -> ParentAnswer {
    if !parent.same_owner {
        ParentAnswer::NotFound
    } else if parent.archive_pending || parent.captured || (parent.rotating && !parent.restored) {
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
    pub starting: bool,
    /// The Agent has no effect in any runtime.
    pub untouched: bool,
    /// Its current operation is an executing start.
    pub executes_start: bool,
}

// Rule — Only the untouched start of an Agent waits for its parent, and only after conflicts on the parent alone.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures claim_exhausted_rule(claim, waits)))]
pub fn start_waits_for_parent(claim: ExhaustedClaim) -> bool {
    claim.waits_for_parent
        && claim.only_parent_conflicts
        && claim.starting
        && claim.untouched
        && claim.executes_start
}

// Rule — After an uncertain commit only the stored Agent itself proves the claim. An absent one proves nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures claim_evidence_rule(same, proved)))]
pub fn stored_agent_proves_claim(same: Option<bool>) -> bool {
    match same {
        Some(same) => same,
        None => false,
    }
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
