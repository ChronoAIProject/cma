//! Exact ordinary acquisition proposal and numbered claim snapshot observations.

use crate::writer::{due, next_revision, ordinary_write, OrdinaryWrite, WorkSchedule};
use cma_sandbox_domain::status::WorkspaceStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_claim_entry_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceOrdinaryProposal {
    pub revision: u64,
    pub holder: String,
    pub fence: u64,
    pub next_fence: u64,
    pub expiry: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceOrdinaryProposalError {
    InvalidLease,
    FenceExhausted,
    RevisionExhausted,
}

// Rule — Check that the exact claimed Workspace schedule is due before ordinary holder/expiry and fence validation. Advance the revision only after a valid ordinary lease; carry the requested holder, exact expiry, write fence and successor revision together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_ordinary_proposal_result(schedule, revision, next_fence, holder, now, expiry, result)))]
pub fn workspace_ordinary_proposal(
    schedule: WorkSchedule<'_>,
    revision: u64,
    next_fence: u64,
    holder: String,
    now: &str,
    expiry: String,
) -> Result<WorkspaceOrdinaryProposal, WorkspaceOrdinaryProposalError> {
    if !due(schedule, now) {
        return Err(WorkspaceOrdinaryProposalError::InvalidLease);
    }
    let (fence, next_fence) = match ordinary_write(next_fence, &holder, now, &expiry) {
        OrdinaryWrite::InvalidLease => return Err(WorkspaceOrdinaryProposalError::InvalidLease),
        OrdinaryWrite::Exhausted => return Err(WorkspaceOrdinaryProposalError::FenceExhausted),
        OrdinaryWrite::Install { fence, next_fence } => (fence, next_fence),
    };
    let Some(revision) = next_revision(revision) else {
        return Err(WorkspaceOrdinaryProposalError::RevisionExhausted);
    };
    Ok(WorkspaceOrdinaryProposal {
        revision,
        holder,
        fence,
        next_fence,
        expiry,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum WorkspaceNumberedReadError<E> {
    Missing,
    Driver(E),
}

// Rule — Preserve an exact numbered snapshot driver failure, and require a found row before reading its Mongo clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_numbered_row_result(observed, result)))]
pub fn workspace_numbered_row<T, E>(
    observed: Result<Option<T>, E>,
) -> Result<T, WorkspaceNumberedReadError<E>> {
    match observed {
        Err(error) => Err(WorkspaceNumberedReadError::Driver(error)),
        Ok(None) => Err(WorkspaceNumberedReadError::Missing),
        Ok(Some(row)) => Ok(row),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceNumberedRoute {
    Creation(i64),
    Removal(i64),
}

// Rule — A malformed Mongo server-clock observation preserves its exact decoder error before choosing the creation or removal numbered route. Preparing uses creation; the remaining states retain the removal route and the same decoded clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_numbered_clock_result(status, observed, result)))]
pub fn workspace_numbered_clock<E>(
    status: WorkspaceStatus,
    observed: Result<i64, E>,
) -> Result<WorkspaceNumberedRoute, E> {
    let now = observed?;
    Ok(if matches!(status, WorkspaceStatus::Preparing) {
        WorkspaceNumberedRoute::Creation(now)
    } else {
        WorkspaceNumberedRoute::Removal(now)
    })
}
