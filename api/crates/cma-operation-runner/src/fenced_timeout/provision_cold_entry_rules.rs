//! Cold ProvisionSandbox entry before any later effect.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provision_cold_entry_rules_spec.rs");

/// What the cold entry has observed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColdEntryObservation<P, W, E> {
    /// Kind and phase before the parent read.
    Gate(MajorOpKind, OpExecPhase),
    /// The parent and admitted Workspace read, or its failure.
    ParentRead(Result<Option<(P, W)>, E>),
}

/// The one next step the cold entry may take.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColdEntryAction<P, W> {
    ReadParentAndWorkspace,
    LoseCustody,
    RetryAfterMillis(u64),
    Continue(P, W),
}

/// Rule — Read the parent and admitted Workspace only for an executing ProvisionSandbox. An absent row loses custody. A failed read retries after 250 ms, doubled for each attempt and capped at 2 seconds.
#[cfg_attr(
    verus_keep_ghost,
    verus_spec(action => ensures provision_cold_entry_result(observed, attempt, action))
)]
pub fn provision_cold_entry<P, W, E>(
    observed: ColdEntryObservation<P, W, E>,
    attempt: u32,
) -> ColdEntryAction<P, W> {
    match observed {
        ColdEntryObservation::ParentRead(Ok(None)) => ColdEntryAction::LoseCustody,
        ColdEntryObservation::ParentRead(Err(_)) => {
            ColdEntryAction::RetryAfterMillis(if attempt == 0 {
                250
            } else if attempt == 1 {
                500
            } else if attempt == 2 {
                1000
            } else {
                2000
            })
        }
        ColdEntryObservation::ParentRead(Ok(Some((parent, workspace)))) => {
            ColdEntryAction::Continue(parent, workspace)
        }
        ColdEntryObservation::Gate(kind, phase) => {
            if matches!(kind, MajorOpKind::ProvisionSandbox)
                && matches!(phase, OpExecPhase::Executing)
            {
                ColdEntryAction::ReadParentAndWorkspace
            } else {
                ColdEntryAction::LoseCustody
            }
        }
    }
}
