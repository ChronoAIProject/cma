//! Parent access and receiver selection for an ordinary Workspace attempt.

use cma_sandbox_domain::{
    lease::{ActiveOpLease, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
    workspace_bootstrap::{
        workspace_bootstrap_allows, BootstrapParent, BootstrapRuntime, BootstrapUse,
        BootstrapWorkspace,
    },
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_runtime_spec.rs");

/// Parent and child policy observations drawn from one Sandbox and Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceParentPolicy<'a> {
    pub parent: BootstrapParent<'a>,
    pub child: BootstrapWorkspace<'a>,
    pub runtime: BootstrapRuntime<'a>,
    pub capturing: bool,
    pub archive_pending: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceRuntimeInspection {
    ParentRetired,
    NotReady,
    Inspect,
}

// Rule — A matching Preparing child of a conclusively retiring parent is terminally refused before runtime readiness. Otherwise only same-owner, credentialed Active or eligible profile-bootstrap inspection can proceed without capture.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_runtime_inspection_result(policy, action)))]
pub fn workspace_runtime_inspection(
    policy: WorkspaceParentPolicy<'_>,
) -> WorkspaceRuntimeInspection {
    let parent = policy.parent;
    let child = policy.child;
    if parent.owner == child.owner
        && matches!(child.status, WorkspaceStatus::Preparing)
        && !policy.capturing
        && !policy.archive_pending
        && matches!(
            parent.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        )
    {
        return WorkspaceRuntimeInspection::ParentRetired;
    }
    if parent.owner != child.owner
        || policy.capturing
        || (!matches!(parent.status, SandboxStatus::Active)
            && !workspace_bootstrap_allows(parent, child, policy.runtime, BootstrapUse::Inspect))
        || !parent.credential_delivered
    {
        WorkspaceRuntimeInspection::NotReady
    } else {
        WorkspaceRuntimeInspection::Inspect
    }
}

// Rule — Publication's parent status is the observed status only with delivered credentials, absent capture and archive, and Active or eligible Prepare bootstrap authority.
#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures workspace_effect_parent_status_result(policy, status)))]
pub fn workspace_effect_parent_status(policy: WorkspaceParentPolicy<'_>) -> Option<SandboxStatus> {
    let parent = policy.parent;
    if !parent.credential_delivered || policy.capturing || policy.archive_pending {
        return None;
    }
    if matches!(parent.status, SandboxStatus::Active)
        || workspace_bootstrap_allows(parent, policy.child, policy.runtime, BootstrapUse::Prepare)
    {
        Some(parent.status)
    } else {
        None
    }
}

/// The exact receiver selected by the parent's stored runtime binding and retained Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceMutationTarget<'a, H> {
    Conflict,
    NotReady,
    Target {
        sandbox: &'a str,
        generation: u64,
        boot: &'a str,
        home: H,
        originating_fence: u64,
    },
}

// Rule — Parent identity, ownership and authority conflicts win before receiver readiness. A selected receiver carries the exact nonzero current generation, nonempty boot, retained home and unchanged originating fence.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures workspace_mutation_target_result(policy, home, originating_fence, target)))]
pub fn workspace_mutation_target<'a, H>(
    policy: WorkspaceParentPolicy<'a>,
    home: Option<H>,
    originating_fence: u64,
) -> WorkspaceMutationTarget<'a, H> {
    let parent = policy.parent;
    let child = policy.child;
    if parent.sandbox_id != child.sandbox_id
        || parent.owner != child.owner
        || (!matches!(parent.status, SandboxStatus::Active)
            && !workspace_bootstrap_allows(parent, child, policy.runtime, BootstrapUse::Prepare))
        || !parent.credential_delivered
        || policy.capturing
        || policy.archive_pending
    {
        return WorkspaceMutationTarget::Conflict;
    }
    let Some((Some(generation), Some(boot))) = policy.runtime.binding else {
        return WorkspaceMutationTarget::NotReady;
    };
    if generation == 0 || generation != policy.runtime.high_water || boot.is_empty() {
        return WorkspaceMutationTarget::NotReady;
    }
    if !matches!(policy.runtime.home, Some((true, false))) {
        return WorkspaceMutationTarget::NotReady;
    }
    let Some(home) = home else {
        return WorkspaceMutationTarget::NotReady;
    };
    WorkspaceMutationTarget::Target {
        sandbox: parent.sandbox_id,
        generation,
        boot,
        home,
        originating_fence,
    }
}

// Rule — Sampling a Workspace effect budget is permitted only for an executing operation with a nonnegative recorded deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures workspace_effect_deadline_result(lease, deadline)))]
pub fn workspace_effect_deadline(lease: &ActiveOpLease) -> Option<u64> {
    let lease = lease.observe();
    if !matches!(lease.phase, OpExecPhase::Executing) || lease.deadline_ms < 0 {
        None
    } else {
        Some(lease.deadline_ms as u64)
    }
}
