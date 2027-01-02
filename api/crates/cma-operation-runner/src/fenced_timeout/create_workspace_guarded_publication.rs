//! Exact parent and numbered rollback write observations for a Workspace publication.

use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    runtime_binding::{same_runtime_binding, RuntimeBinding},
    status::{SandboxStatus, WorkspaceStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_guarded_publication_spec.rs");

/// Parent coordinates read under the transaction's Sandbox lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspacePublicationParent<'a> {
    pub owner: &'a str,
    pub status: SandboxStatus,
    pub credential_generation: u64,
    pub runtime: Option<&'a RuntimeBinding>,
    pub runtime_high_water: u64,
    pub capturing: bool,
    pub archive_pending: bool,
}

// Rule — The parent row must retain its exact owner, status, key generation, complete runtime binding and high water, with no current capture or archive. Compare the exact retained Home pair only after the earlier identity checks agree.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires workspace_home_comparison_bound(expected, observed, expected_home, observed_home, same_home),
    ensures workspace_locked_publication_parent_result(expected, observed, expected_home, observed_home, same_home, allowed),
))]
pub fn workspace_locked_publication_parent_matches<H>(
    expected: WorkspacePublicationParent<'_>,
    observed: WorkspacePublicationParent<'_>,
    expected_home: H,
    observed_home: H,
    same_home: impl FnOnce(H, H) -> bool,
) -> bool {
    expected.owner == observed.owner
        && expected.status as u8 == observed.status as u8
        && expected.credential_generation == observed.credential_generation
        && match (expected.runtime, observed.runtime) {
            (None, None) => true,
            (Some(expected), Some(observed)) => same_runtime_binding(expected, observed),
            _ => false,
        }
        && same_home(expected_home, observed_home)
        && expected.runtime_high_water == observed.runtime_high_water
        && !observed.capturing
        && !observed.archive_pending
}

/// Exactly the numbered identity, server-time comparison and paired phase write used by the rollback guard.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceRollbackFence<'a> {
    pub status: &'static str,
    pub kind: &'static str,
    pub operation: &'a str,
    pub member: &'a str,
    pub fence: u64,
    pub deadline_at_ms: i64,
    pub phase: &'static str,
    pub rollback_phase: &'static str,
    pub deadline_comparison: &'static str,
}

// Rule — Fence only executing CreateWorkspace or RemoveWorkspace custody on its corresponding status, at or after its original server-time deadline. Both numbered phase fields receive FencingRollback under the original identity.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures workspace_rollback_fence_result(status, lease, plan)))]
pub fn workspace_rollback_fence(
    status: WorkspaceStatus,
    lease: &ActiveOpLease,
) -> Option<WorkspaceRollbackFence<'_>> {
    let lease = lease.observe();
    let (status, kind) = match (status, lease.kind) {
        (WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace) => {
            ("preparing", "create_workspace")
        }
        (WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace) => {
            ("removing", "remove_workspace")
        }
        _ => return None,
    };
    if !matches!(lease.phase, OpExecPhase::Executing) {
        return None;
    }
    Some(WorkspaceRollbackFence {
        status,
        kind,
        operation: lease.id,
        member: lease.owner,
        fence: lease.fence,
        deadline_at_ms: lease.deadline_ms,
        phase: "executing",
        rollback_phase: "fencing_rollback",
        deadline_comparison: "$lte",
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceRollbackWrite {
    Applied,
    InspectMiss,
}

// Rule — Exactly one matched conditional write confirms the paired rollback fence; every other count requires checking the guarded miss.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_rollback_write_result(matched, action)))]
pub fn workspace_rollback_write(matched: u64) -> WorkspaceRollbackWrite {
    if matched == 1 {
        WorkspaceRollbackWrite::Applied
    } else {
        WorkspaceRollbackWrite::InspectMiss
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum WorkspaceFenceObservation {
    Current,
    Stale,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceFenceMiss {
    Stale,
    Superseded,
}

// Rule — Only an observed stale write fence reports stale custody; a current-but-unmatched or superseded row reports supersession.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_fence_miss_result(observed, action)))]
pub fn workspace_fence_miss(observed: WorkspaceFenceObservation) -> WorkspaceFenceMiss {
    match observed {
        WorkspaceFenceObservation::Stale => WorkspaceFenceMiss::Stale,
        WorkspaceFenceObservation::Current | WorkspaceFenceObservation::Superseded => {
            WorkspaceFenceMiss::Superseded
        }
    }
}
