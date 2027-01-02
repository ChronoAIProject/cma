//! Exact terminal Workspace aggregate fields, retaining the rest of the record.

use cma_sandbox_domain::{status::WorkspaceStatus, SandboxModelError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_terminal_frame_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceTransitionFrame<F, T> {
    pub status: WorkspaceStatus,
    pub failure: Option<F>,
    pub revision: u64,
    pub ready_at: Option<T>,
    pub removed_at: Option<T>,
}

// Rule — Failure shape precedes lifecycle edge validation, which precedes the Ready commit requirement and revision exhaustion. On success advance the revision once and change only the requested status, failure, and its exact Ready or Removed timestamp; retain all other timestamps.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_transition_frame_result(current, next, revision, resolved_commit_present, failure, at, ready_at, removed_at, result)))]
pub fn workspace_transition_frame<F, T>(
    current: WorkspaceStatus,
    next: WorkspaceStatus,
    revision: u64,
    resolved_commit_present: bool,
    failure: Option<F>,
    at: T,
    ready_at: Option<T>,
    removed_at: Option<T>,
) -> Result<WorkspaceTransitionFrame<F, T>, SandboxModelError> {
    if matches!(next, WorkspaceStatus::Failed) != failure.is_some() {
        return Err(SandboxModelError::InvalidValue {
            field: "workspace.failed",
        });
    }
    let status = current.transition(next)?;
    if matches!(status, WorkspaceStatus::Ready) && !resolved_commit_present {
        return Err(SandboxModelError::InvalidValue {
            field: "workspace.resolved_commit",
        });
    }
    let revision = revision
        .checked_add(1)
        .ok_or(SandboxModelError::InvalidValue {
            field: "workspace.revision",
        })?;
    let (ready_at, removed_at) = match status {
        WorkspaceStatus::Ready => (Some(at), removed_at),
        WorkspaceStatus::Removed => (ready_at, Some(at)),
        _ => (ready_at, removed_at),
    };
    Ok(WorkspaceTransitionFrame {
        status,
        failure,
        revision,
        ready_at,
        removed_at,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceRecoverySource<S> {
    Snapshot(Option<S>),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceRecoverySourceWrite<S> {
    Keep,
    Replace(Option<S>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceRecoverySettlement<F, S> {
    pub failure: Option<F>,
    pub source_commit: WorkspaceRecoverySourceWrite<S>,
}

// Rule — Settle only the last recovery attempt whose operation ID exactly equals the completed numbered operation. Copy its exact failure; only successful initialization of a snapshot replaces the initialized source commit, including genuine absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_recovery_settlement_result(attempt, operation, failure, source, result)))]
pub fn workspace_recovery_settlement<F, S>(
    attempt: Option<&str>,
    operation: &str,
    failure: Option<F>,
    source: WorkspaceRecoverySource<S>,
) -> Option<WorkspaceRecoverySettlement<F, S>> {
    let attempt = attempt?;
    if attempt != operation {
        return None;
    }
    let source_commit = match (failure.is_none(), source) {
        (true, WorkspaceRecoverySource::Snapshot(commit)) => {
            WorkspaceRecoverySourceWrite::Replace(commit)
        }
        _ => WorkspaceRecoverySourceWrite::Keep,
    };
    Some(WorkspaceRecoverySettlement {
        failure,
        source_commit,
    })
}

// Rule — A decoded profile name must match the requested Workspace name. Preserve the original decode error, and return the exact mismatch refusal only for a different readable name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_recovery_name_result(observed, expected, mismatch, result)))]
pub fn workspace_recovery_name<E>(
    observed: Result<String, E>,
    expected: &str,
    mismatch: E,
) -> Result<(), E> {
    match observed {
        Ok(name) if name.as_str() == expected => Ok(()),
        Ok(_) => Err(mismatch),
        Err(error) => Err(error),
    }
}
