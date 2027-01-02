//! The scoped RemoveWorkspace claim after the transaction decodes its incumbent.

use cma_operation_runner::writer::{ClaimRequest, ObservedCustody};
use cma_sandbox_domain::{lease::ActiveOpLease, status::WorkspaceStatus};

use crate::workspace_worker_store::scoped_evidence::lease_choice::{
    plan_scoped_removal, removal_result,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_claim_rules_spec.rs");

/// The Workspace and target observed by the numbered claim read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceRemovalClaim<'a> {
    pub workspace: &'a str,
    pub status: WorkspaceStatus,
    pub revision: u64,
    pub target_present: bool,
    pub request: ClaimRequest,
}

/// A malformed incumbent is distinct from a refused claim write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceRemovalClaimError<E> {
    Decode(E),
    Conflict,
}

// Rule — Preserve the original decoder error and decline a missing incumbent.
// Otherwise use the same observed lease, target and claim clock for takeover
// or the canonical unpinned restart.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    workspace_removal_claim_result(observed, claim, result),
))]
pub fn workspace_removal_claim<E>(
    observed: Result<Option<(ActiveOpLease, ObservedCustody)>, E>,
    claim: WorkspaceRemovalClaim<'_>,
) -> Result<Option<ActiveOpLease>, WorkspaceRemovalClaimError<E>> {
    let (lease, custody) = match observed {
        Ok(Some(incumbent)) => incumbent,
        Ok(None) => return Ok(None),
        Err(error) => return Err(WorkspaceRemovalClaimError::Decode(error)),
    };
    let plan = plan_scoped_removal(
        claim.workspace,
        claim.status,
        claim.revision,
        &lease,
        custody,
        claim.target_present,
        claim.request,
    );
    match removal_result(plan) {
        Ok(lease) => Ok(lease),
        Err(()) => Err(WorkspaceRemovalClaimError::Conflict),
    }
}
