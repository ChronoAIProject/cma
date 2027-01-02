//! Choose the transaction continuation and hydrate only a confirmed paired Workspace claim.

use crate::transaction::{stage_numbered, StagedClaim, StagedWork};
use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_claim_transaction_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceClaimStage<C, O> {
    Claimed(C),
    Declined,
    ParentMissing(O),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceClaimFinish<C, O, E> {
    Commit(C),
    AbortOrphan(O),
    Abort(Result<(), E>),
}

// Rule — Only the exact jointly staged claim reaches commit. Missing parent carries the exact orphan evidence into abort before any deferred work; decline and error only abort, retaining the original error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_claim_finish_result(observed, action)))]
pub fn workspace_claim_finish<C, O, E>(
    observed: Result<WorkspaceClaimStage<C, O>, E>,
) -> WorkspaceClaimFinish<C, O, E> {
    match observed {
        Ok(WorkspaceClaimStage::Claimed(claim)) => WorkspaceClaimFinish::Commit(claim),
        Ok(WorkspaceClaimStage::ParentMissing(orphan)) => WorkspaceClaimFinish::AbortOrphan(orphan),
        Ok(WorkspaceClaimStage::Declined) => WorkspaceClaimFinish::Abort(Ok(())),
        Err(error) => WorkspaceClaimFinish::Abort(Err(error)),
    }
}

/// The actual numbered write result retains opaque driver and domain errors distinctly.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceNumberedFault<D, E> {
    Domain(D),
    Driver { error: E, transient: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum WorkspaceClaimFailure<D, E> {
    Domain(D),
    Driver(E),
}

// Rule — Advance the ordinary staged Workspace only after an applied numbered claim. A transient driver error declines, a permanent driver error is unavailable with its exact payload, and all domain errors retain their identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_numbered_claim_result(work, observed, result)))]
pub fn workspace_numbered_claim<T, O, D, E>(
    work: StagedWork<T>,
    observed: Result<bool, WorkspaceNumberedFault<D, E>>,
) -> Result<WorkspaceClaimStage<StagedClaim<T>, O>, WorkspaceClaimFailure<D, E>> {
    match observed {
        Ok(applied) => match stage_numbered(work, applied) {
            Some(claim) => Ok(WorkspaceClaimStage::Claimed(claim)),
            None => Ok(WorkspaceClaimStage::Declined),
        },
        Err(WorkspaceNumberedFault::Domain(error)) => Err(WorkspaceClaimFailure::Domain(error)),
        Err(WorkspaceNumberedFault::Driver {
            transient: true, ..
        }) => Ok(WorkspaceClaimStage::Declined),
        Err(WorkspaceNumberedFault::Driver {
            error,
            transient: false,
        }) => Err(WorkspaceClaimFailure::Driver(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceClaimHydration<T> {
    pub ordinary: T,
    pub expiry: String,
    pub numbered: ActiveOpLease,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceClaimHydrationError {
    MissingOrdinary,
}

// Rule — A missing or different returned fence declines without touching either in-memory custody record. An exact returned fence requires ordinary custody and carries the exact selected numbered lease and capped expiry to hydrate both records.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_claim_hydration_result(returned, ordinary, numbered, expiry, result)))]
pub fn workspace_claim_hydration<T>(
    returned: Option<u64>,
    ordinary: Option<T>,
    numbered: ActiveOpLease,
    expiry: String,
) -> Result<Option<WorkspaceClaimHydration<T>>, WorkspaceClaimHydrationError> {
    if !crate::writer::applied(numbered.observe().fence, returned) {
        return Ok(None);
    }
    let ordinary = ordinary.ok_or(WorkspaceClaimHydrationError::MissingOrdinary)?;
    Ok(Some(WorkspaceClaimHydration {
        ordinary,
        expiry,
        numbered,
    }))
}
