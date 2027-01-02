//! Memory Workspace reads and publication rechecks under one state lock.

use crate::writer::{
    authority, live, publication_parent_matches, publication_target_matches, PublicationParent,
    PublicationTarget,
};
use cma_sandbox_domain::{lease::ActiveOpLease, status::WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_memory_custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryClaimLookup<W, P> {
    Workspace(Option<W>),
    Parent { workspace: W, parent: Option<P> },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryClaimNext<W, P> {
    Absent,
    ReadParent(W),
    ParentMissing,
    CheckEligibility { workspace: W, parent: P },
}

// Rule — Return absence without a parent read when no Workspace exists. A present Workspace requests its parent. The missing-parent observation refuses before eligibility; a found pair retains the exact records for the existing kind rule.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures memory_claim_lookup_result(observed, next)))]
pub fn memory_claim_lookup<W, P>(observed: MemoryClaimLookup<W, P>) -> MemoryClaimNext<W, P> {
    match observed {
        MemoryClaimLookup::Workspace(None) => MemoryClaimNext::Absent,
        MemoryClaimLookup::Workspace(Some(workspace)) => MemoryClaimNext::ReadParent(workspace),
        MemoryClaimLookup::Parent { parent: None, .. } => MemoryClaimNext::ParentMissing,
        MemoryClaimLookup::Parent {
            workspace,
            parent: Some(parent),
        } => MemoryClaimNext::CheckEligibility { workspace, parent },
    }
}

/// Read only when an ordinary claim exists and its exact aggregate compares equal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemoryWorkspaceExpiry<'a> {
    pub stamp: &'a str,
    pub holder: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryWorkspaceContent<'a, W> {
    MissingWork,
    Compare {
        expiry: MemoryWorkspaceExpiry<'a>,
        current: W,
        claimed: W,
    },
}

// Rule — Missing ordinary custody refuses before comparing either aggregate. Compare the exact current and claimed pair and request expiry parsing only on equality, carrying the unchanged stored holder and timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(expiry =>
    requires memory_workspace_content_comparison_bound(observed, same),
    ensures memory_workspace_expiry_read_result(observed, same, expiry),
))]
pub fn memory_workspace_expiry_read<'a, W>(
    observed: MemoryWorkspaceContent<'a, W>,
    same: impl FnOnce(W, W) -> bool,
) -> Option<MemoryWorkspaceExpiry<'a>> {
    match observed {
        MemoryWorkspaceContent::MissingWork => None,
        MemoryWorkspaceContent::Compare {
            expiry,
            current,
            claimed,
        } => {
            if same(current, claimed) {
                Some(expiry)
            } else {
                None
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum MemoryWorkspaceCustodyError<E> {
    Conflict,
    Observation(E),
}

// Rule — Preserve the exact expiry parser error before checking live custody. Both ordinary and numbered leases must still be live and agree on owner and operation kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_live_result(expiry, status, holder, numbered, now, result)))]
pub fn memory_workspace_live<E>(
    expiry: Result<i64, E>,
    status: WorkspaceStatus,
    holder: &str,
    numbered: &ActiveOpLease,
    now: i64,
) -> Result<(), MemoryWorkspaceCustodyError<E>> {
    let expiry = match expiry {
        Ok(expiry) => expiry,
        Err(error) => return Err(MemoryWorkspaceCustodyError::Observation(error)),
    };
    if live(true, status, Some(expiry), holder, numbered, now) {
        Ok(())
    } else {
        Err(MemoryWorkspaceCustodyError::Conflict)
    }
}

// Rule — The actual target must be built before the locked parent is compared. Preserve the target-builder's exact error, and return the exact target only when parent custody agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_parent_target_result(built, actual, supplied, result)))]
pub fn memory_workspace_parent_target<T, E>(
    built: Result<T, E>,
    actual: PublicationParent<'_>,
    supplied: PublicationParent<'_>,
) -> Result<T, MemoryWorkspaceCustodyError<E>> {
    let target = match built {
        Ok(target) => target,
        Err(error) => return Err(MemoryWorkspaceCustodyError::Observation(error)),
    };
    if !publication_parent_matches(actual, supplied) {
        return Err(MemoryWorkspaceCustodyError::Conflict);
    }
    Ok(target)
}

// Rule — A supplied target-build error wins over target or pin mismatch. Only the actual and supplied targets matching every coordinate can advance to the later pin check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_target_result(actual, supplied, result)))]
pub fn memory_workspace_target<E>(
    actual: PublicationTarget<'_>,
    supplied: Result<PublicationTarget<'_>, E>,
) -> Result<(), MemoryWorkspaceCustodyError<E>> {
    let supplied = match supplied {
        Ok(supplied) => supplied,
        Err(error) => return Err(MemoryWorkspaceCustodyError::Observation(error)),
    };
    if !publication_target_matches(Some(actual), supplied) {
        return Err(MemoryWorkspaceCustodyError::Conflict);
    }
    Ok(())
}

// Rule — After the live ordinary check, the numbered custody and the retained original effect fence must agree; carry the exact effect to target resolution only on agreement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_authority_result(effect, current, supplied, origin, result)))]
pub fn memory_workspace_authority<T>(
    effect: T,
    current: &ActiveOpLease,
    supplied: &ActiveOpLease,
    origin: u64,
) -> Option<T> {
    if authority(current, supplied, origin) {
        Some(effect)
    } else {
        None
    }
}

// Rule — Publication returns the exact previously authorized effect only when the actual locked target matches every coordinate of the stored pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_workspace_pin_result(effect, pinned, target, result)))]
pub fn memory_workspace_pin<T>(
    effect: T,
    pinned: Option<PublicationTarget<'_>>,
    target: PublicationTarget<'_>,
) -> Option<T> {
    if publication_target_matches(pinned, target) {
        Some(effect)
    } else {
        None
    }
}
