//! Ordered authorization for a scoped Workspace transaction.

use cma_sandbox_domain::placement::WorkScope;

use crate::writer::{due, grant, parent_allows_claim, Commit, Grant, ParentSnapshot, WorkSchedule};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transaction_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ScopePermit {
    _private: (),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentPermit {
    revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LockedParent {
    _private: (),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FloorRetained {
    _private: (),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StagedWork<T> {
    _floor: FloorRetained,
    pub workspace: T,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StagedClaim<T> {
    workspace: T,
}

/// Placement coordinates projected from the candidate and its Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimPlacement<'a> {
    pub revision: u64,
    pub shard: u16,
    pub canonical_shard: u16,
    pub candidate_parent: &'a str,
    pub workspace_parent: &'a str,
}

/// Rule — Authorize a scoped transaction only for a current placement, canonical parent and due work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_permit_result(
    scope, protocol, placement, schedule, now, result,
)))]
pub fn scope_permit(
    scope: &WorkScope<'_>,
    protocol: u32,
    placement: ClaimPlacement<'_>,
    schedule: WorkSchedule<'_>,
    now: &str,
) -> Option<ScopePermit> {
    if scope.protocol != protocol
        || !scope.accepts_placement(
            placement.revision,
            placement.shard,
            placement.canonical_shard,
        )
        || placement.candidate_parent != placement.workspace_parent
        || !due(schedule, now)
    {
        return None;
    }
    Some(ScopePermit { _private: () })
}

/// Rule — A scope permit can lock only an eligible observed parent at the observed revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_permit_result(parent, revision, result)))]
pub fn parent_permit(
    _scope: ScopePermit,
    parent: ParentSnapshot<'_>,
    revision: u64,
) -> Option<ParentPermit> {
    if parent_allows_claim(parent) {
        Some(ParentPermit { revision })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl ParentPermit {
    /// Rule — Read the exact revision selected for the parent write.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_revision_result(self, result)))]
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

/// Rule — Advance the transaction only if exactly one parent matched the selected revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures locked_result(matched_count, result)))]
pub fn parent_locked(_parent: ParentPermit, matched_count: u64) -> Option<LockedParent> {
    if matched_count == 1 {
        Some(LockedParent { _private: () })
    } else {
        None
    }
}

/// Rule — Require a successful schema floor write after acquiring the parent lock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures floor_result(retained, result)))]
pub fn floor_retained<E>(
    _parent: LockedParent,
    retained: Result<(), E>,
) -> Result<FloorRetained, E> {
    retained?;
    Ok(FloorRetained { _private: () })
}

/// Rule — Stage exactly the ordinary claim returned by the store, retaining the parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_work_result(workspace, result)))]
pub fn stage_work<T>(floor: FloorRetained, workspace: Option<T>) -> Option<StagedWork<T>> {
    match workspace {
        Some(workspace) => Some(StagedWork {
            _floor: floor,
            workspace,
        }),
        None => None,
    }
}

/// Rule — A declined numbered claim cannot reach commit; otherwise retain the staged workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_numbered_result(work, applied, result)))]
pub fn stage_numbered<T>(work: StagedWork<T>, applied: bool) -> Option<StagedClaim<T>> {
    if applied {
        Some(StagedClaim {
            workspace: work.workspace,
        })
    } else {
        None
    }
}

/// Rule — Only a committed transaction with both staged claims returns the exact workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finish_claim_result(claim, commit, result)))]
pub fn finish_claim<T, E>(claim: StagedClaim<T>, commit: Commit<E>) -> Result<Option<T>, E> {
    match grant(commit) {
        Grant::Granted => Ok(Some(claim.workspace)),
        Grant::Declined => Ok(None),
        Grant::Unavailable(error) => Err(error),
    }
}

/// Rule — After an abort attempt, carry the exact orphan evidence only outside active work authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_result(evidence, authority_active, result)))]
pub fn orphan_after_abort<T, E>(
    evidence: T,
    _attempt: Result<(), E>,
    authority_active: bool,
) -> Option<T> {
    if authority_active {
        None
    } else {
        Some(evidence)
    }
}
