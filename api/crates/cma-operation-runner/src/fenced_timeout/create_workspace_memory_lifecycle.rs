//! Decisions between the locked memory Workspace reads and writes.

use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_memory_lifecycle_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryReconcileObservation<'a, U, P, T, E> {
    Pin(Option<U>),
    Parent {
        pin: U,
        owner: &'a str,
        parent: Option<(&'a str, SandboxStatus, P)>,
    },
    Target(Result<T, MemoryReconcileTargetError<E>>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryReconcileTargetError<E> {
    Conflict,
    Other(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MemoryReconcileNext<U, P, T, E> {
    Continue,
    ReadParent(U),
    CheckTarget { pin: U, parent: P },
    Compare(Option<T>),
    Conflict,
    Error(E),
}

// Rule — Before the first pin continue without reading a parent. A pinned operation requires the actual parent and owner before retirement may continue. A target conflict supplies absence to the displacement check, while any other target error is returned unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures memory_initialization_reconcile_result(observed, next)))]
pub fn memory_initialization_reconcile<U, P, T, E>(
    observed: MemoryReconcileObservation<'_, U, P, T, E>,
) -> MemoryReconcileNext<U, P, T, E> {
    use MemoryReconcileNext as Next;
    match observed {
        MemoryReconcileObservation::Pin(None) => Next::Continue,
        MemoryReconcileObservation::Pin(Some(pin)) => Next::ReadParent(pin),
        MemoryReconcileObservation::Parent { pin, owner, parent } => match parent {
            Some((actual, status, parent)) if actual == owner => match status {
                SandboxStatus::Retiring | SandboxStatus::Retired => Next::Continue,
                _ => Next::CheckTarget { pin, parent },
            },
            _ => Next::Conflict,
        },
        MemoryReconcileObservation::Target(Ok(target)) => Next::Compare(Some(target)),
        MemoryReconcileObservation::Target(Err(MemoryReconcileTargetError::Conflict)) => {
            Next::Compare(None)
        }
        MemoryReconcileObservation::Target(Err(MemoryReconcileTargetError::Other(error))) => {
            Next::Error(error)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MemoryClaimRoute<T> {
    Create(Option<T>),
    Remove(T),
    Decline,
}

// Rule — An admitted creation may start without an incumbent. Every other admitted route requires the exact retained effect. Absent eligibility declines.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures memory_workspace_claim_route_result(kind, effect, route)))]
pub fn memory_workspace_claim_route<T>(
    kind: Option<MajorOpKind>,
    effect: Option<T>,
) -> MemoryClaimRoute<T> {
    match (kind, effect) {
        (Some(MajorOpKind::CreateWorkspace), effect) => MemoryClaimRoute::Create(effect),
        (Some(_), Some(effect)) => MemoryClaimRoute::Remove(effect),
        _ => MemoryClaimRoute::Decline,
    }
}

// Rule — A numbered memory expiry renders only a nonnegative Unix millisecond value, preserving the exact value.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures memory_numbered_expiry_result(expiry, value)))]
pub fn memory_numbered_expiry(expiry: i64) -> Option<u64> {
    if expiry < 0 {
        None
    } else {
        Some(expiry as u64)
    }
}

// Rule — An absent expected snapshot admits the comparison. A present expected snapshot uses the answer on that exact pair of actual aggregates.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees =>
    requires memory_workspace_expectation_bound(expected, current, same),
    ensures memory_workspace_expectation_result(expected, current, same, agrees),
))]
pub fn memory_workspace_expectation<W>(
    expected: Option<W>,
    current: W,
    same: impl FnOnce(W, W) -> bool,
) -> bool {
    match expected {
        None => true,
        Some(expected) => same(expected, current),
    }
}

// Rule — Only a representable parsed whole-second Unix timestamp can convert to its exact signed millisecond value.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures memory_timestamp_millis_result(seconds, value)))]
pub fn memory_timestamp_millis(seconds: Option<u64>) -> Option<i64> {
    match seconds {
        Some(seconds) if seconds <= (i64::MAX as u64) / 1_000 => Some((seconds as i64) * 1_000),
        _ => None,
    }
}

// Rule — An exact stored effect and a selected expiry fence are both required to authorize a phase write. The selected row and phase are returned unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures memory_expiry_write_result(phase, effect, write)))]
pub fn memory_expiry_write<T>(
    phase: Option<OpExecPhase>,
    effect: Option<T>,
) -> Option<(T, OpExecPhase)> {
    match (phase, effect) {
        (Some(phase), Some(effect)) => Some((effect, phase)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MemoryReadyCommitError<E> {
    Invalid(E),
    Missing,
}

// Rule — A failed normalization keeps its original error. A successful normalization still requires the actual stored commit before publishing Ready.
#[cfg_attr(verus_keep_ghost, verus_spec(commit => ensures memory_ready_commit_result(normalized, stored, commit)))]
pub fn memory_ready_commit<C, E>(
    normalized: Result<(), E>,
    stored: Option<C>,
) -> Result<C, MemoryReadyCommitError<E>> {
    match (normalized, stored) {
        (Err(error), _) => Err(MemoryReadyCommitError::Invalid(error)),
        (Ok(()), Some(commit)) => Ok(commit),
        (Ok(()), None) => Err(MemoryReadyCommitError::Missing),
    }
}

// Rule — A successful terminal publication authorizes writing the original effect with the exact discard witness. A failed terminal publication returns only its original error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_discard_write_result(published, effect, operation, fence, result)))]
pub fn memory_discard_write<W, T, E>(
    published: Result<W, E>,
    effect: T,
    operation: &str,
    fence: u64,
) -> Result<(W, T, &str, u64), E> {
    match published {
        Ok(workspace) => Ok((workspace, effect, operation, fence)),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleWorkspaceChild<'a> {
    pub parent_owner: &'a str,
    pub child_owner: &'a str,
    pub parent_id: &'a str,
    pub child_parent: &'a str,
    pub profile_slot: Option<u16>,
    pub profile_matches: bool,
    pub status: WorkspaceStatus,
    pub failed: bool,
    pub removed: bool,
}

// Rule — The Lifecycle bootstrap child belongs to the same owner and Sandbox, has its declared profile, and is Preparing or Ready without a failure or removal stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures lifecycle_workspace_child_result(child, allowed)))]
pub fn lifecycle_workspace_child(child: LifecycleWorkspaceChild<'_>) -> bool {
    child.parent_owner == child.child_owner
        && child.parent_id == child.child_parent
        && child.profile_slot.is_some()
        && child.profile_matches
        && matches!(
            child.status,
            WorkspaceStatus::Preparing | WorkspaceStatus::Ready
        )
        && !child.failed
        && !child.removed
}

// Rule — Defer only the preparing original Lifecycle profile child without recovery until the credential and runtime have both arrived.
#[cfg_attr(verus_keep_ghost, verus_spec(deferred => ensures lifecycle_workspace_deferral_result(lifecycle, child, status, recovery, credential, runtime, deferred)))]
pub fn lifecycle_workspace_deferral(
    lifecycle: bool,
    child: bool,
    status: WorkspaceStatus,
    recovery: bool,
    credential: bool,
    runtime: bool,
) -> bool {
    lifecycle
        && child
        && matches!(status, WorkspaceStatus::Preparing)
        && !recovery
        && (!credential || !runtime)
}
