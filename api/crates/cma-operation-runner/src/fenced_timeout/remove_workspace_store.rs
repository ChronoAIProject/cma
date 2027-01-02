//! Decisions over the removal worker and store observations.

use crate::removal::{RemovalCascade, removal_cascade};
use crate::writer::binding;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::WorkspaceStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remove_workspace_store_spec.rs");

/// Rule — A successful clock observation supplies the exact remaining budget.
/// A failed observation supplies no forward budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_budget_sample_result(observed, result)))]
pub fn removal_budget_sample<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(budget) => Some(budget),
        Err(_) => None,
    }
}

/// Rule — A saved binding permits a numbered claim only with a positive Boolean
/// from the raw read. An absent binding stays absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_binding_read_result(present, observed, result)))]
pub fn removal_binding_read<E>(present: bool, observed: Result<bool, E>) -> Option<bool> {
    let observed = match observed {
        Ok(value) => Some(value),
        Err(_) => None,
    };
    binding(present, observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalOfflineObservation<E> {
    Workspace(WorkspaceStatus),
    ParentNotReady,
    Error(E),
}

/// Rule — Offline settlement completes only at Removed. A not-ready parent
/// waits; every other store error is returned with its original payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_memory_offline_result(observed, result)))]
pub fn removal_offline_result_from_store<E>(
    observed: RemovalOfflineObservation<E>,
) -> Result<bool, E> {
    match observed {
        RemovalOfflineObservation::Workspace(status) => {
            Ok(matches!(status, WorkspaceStatus::Removed))
        }
        RemovalOfflineObservation::ParentNotReady => Ok(false),
        RemovalOfflineObservation::Error(error) => Err(error),
    }
}

/// Rule — Keep the exact held effect only on a Removing Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_offline_effect_result(status, effect, result)))]
pub fn removal_offline_effect<T>(status: WorkspaceStatus, effect: Option<T>) -> Option<T> {
    if matches!(status, WorkspaceStatus::Removing) {
        effect
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceMemoryPin {
    Conflict,
    InspectRemovalVictims,
    Pin,
}

/// Rule — Refuse an unqualified target before reading child evidence. An
/// allowed removal must read its victims before it can write the pin.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_memory_pin_result(kind, target_allowed, action)))]
pub fn workspace_memory_pin(kind: MajorOpKind, target_allowed: bool) -> WorkspaceMemoryPin {
    if !target_allowed {
        WorkspaceMemoryPin::Conflict
    } else if matches!(kind, MajorOpKind::RemoveWorkspace) {
        WorkspaceMemoryPin::InspectRemovalVictims
    } else {
        WorkspaceMemoryPin::Pin
    }
}

/// Rule — A missing locked parent refuses. Compare the original captured parent
/// and the exact locked row once if it exists.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    requires memory_removal_parent_comparison_one_answer(locked, captured, same),
    ensures memory_removal_locked_parent_result(locked, captured, matched),
))]
pub fn memory_removal_locked_parent<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    locked: Option<&'a P>,
    captured: &'a P,
    same: F,
) -> bool {
    match locked {
        Some(observed) => same(observed, captured),
        None => false,
    }
}

/// Rule — Decide from the actual numbered phase. Rollback may wait or finish
/// terminal victims, and only executing custody can stage child controls.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures removal_cascade_in_phase_result(victims_match, terminal, phase, action)))]
pub fn removal_cascade_in_phase(
    victims_match: bool,
    terminal: bool,
    phase: OpExecPhase,
) -> RemovalCascade {
    removal_cascade(
        victims_match,
        terminal,
        matches!(phase, OpExecPhase::FencingRollback),
    )
}

/// Rule — Read terminal victims only after the original kind and cutoff permit removal publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires memory_removal_publication_reader_ready(kind, phase, now, deadline, terminal),
    ensures memory_removal_publication_result(kind, phase, now, deadline, terminal, result),
))]
pub fn memory_removal_publication(
    kind: MajorOpKind,
    phase: OpExecPhase,
    now: i64,
    deadline: i64,
    terminal: impl FnOnce() -> bool,
) -> bool {
    if !super::remove_workspace_rules::removal_publication_allowed(kind, phase, now, deadline, true) {
        return false;
    }
    terminal()
}
