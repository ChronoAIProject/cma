//! Initialization target pin and terminal publication decisions under the memory Store lock.

use super::create_workspace_publication::WorkspacePublicationFields;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_memory_terminal_spec.rs");

// Rule — Fence an executing Workspace at its deadline including equality. An already rollback-fenced or still-live lease does not create another phase write.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures memory_workspace_expiry_fence_result(lease, now, phase)))]
pub fn memory_workspace_expiry_fence(lease: &ActiveOpLease, now: i64) -> Option<OpExecPhase> {
    let lease = lease.observe();
    if matches!(lease.phase, OpExecPhase::Executing) && now >= lease.deadline_ms {
        Some(OpExecPhase::FencingRollback)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryCreateWorkspaceEffect<'a, S, C, F> {
    Ready {
        candidate: WorkspacePublicationFields<'a>,
        source: S,
        resolved: Option<C>,
    },
    Discard {
        failure: F,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemoryCreateWorkspacePublication<'a, S, C, F> {
    Ready {
        source: S,
        resolved: C,
    },
    Discard {
        failure: F,
        operation: &'a str,
        fence: u64,
    },
    Conflict,
}

// Rule — After memory custody checks, Ready requires executing CreateWorkspace before the deadline, exact immutable candidate fields and a present commit, then keeps its exact source and commit. A confirmed discard needs CreateWorkspace and retains its exact failure and numbered operation/fence, including at the deadline or in rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures memory_create_workspace_publication_result(claimed, lease, now, effect, action)))]
pub fn memory_create_workspace_publication<'a, S, C, F>(
    claimed: WorkspacePublicationFields<'_>,
    lease: &'a ActiveOpLease,
    now: i64,
    effect: MemoryCreateWorkspaceEffect<'_, S, C, F>,
) -> MemoryCreateWorkspacePublication<'a, S, C, F> {
    let lease = lease.observe();
    if !matches!(lease.kind, MajorOpKind::CreateWorkspace) {
        return MemoryCreateWorkspacePublication::Conflict;
    }
    match effect {
        MemoryCreateWorkspaceEffect::Ready {
            candidate,
            source,
            resolved,
        } => {
            if !matches!(lease.phase, OpExecPhase::Executing)
                || now >= lease.deadline_ms
                || claimed.id != candidate.id
                || claimed.owner != candidate.owner
                || claimed.sandbox != candidate.sandbox
                || claimed.name != candidate.name
                || claimed.path != candidate.path
                || claimed.revision != candidate.revision
            {
                return MemoryCreateWorkspacePublication::Conflict;
            }
            match resolved {
                Some(resolved) => MemoryCreateWorkspacePublication::Ready { source, resolved },
                None => MemoryCreateWorkspacePublication::Conflict,
            }
        }
        MemoryCreateWorkspaceEffect::Discard { failure } => {
            MemoryCreateWorkspacePublication::Discard {
                failure,
                operation: lease.id,
                fence: lease.fence,
            }
        }
    }
}
