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

// Rule — Convert the exact magnitude of the sampled clock relative to Unix epoch to its signed nanoseconds, preserving before-epoch samples and refusing only unrepresentable magnitudes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_epoch_nanos_result(observed, result)))]
pub fn workspace_epoch_nanos(observed: Result<u128, u128>) -> Option<i128> {
    match observed {
        Ok(magnitude) if magnitude <= i128::MAX as u128 => Some(magnitude as i128),
        Err(magnitude) if magnitude <= i128::MAX as u128 => Some(-(magnitude as i128)),
        Err(magnitude) if magnitude == i128::MAX as u128 + 1 => Some(i128::MIN),
        _ => None,
    }
}

// Rule — A sampled Workspace deadline admits the exact nonnegative remaining duration, including zero at equality. Refuse a past deadline or a duration outside the standard seconds/nanoseconds representation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_effect_duration_result(deadline_ms, now_epoch_ns, result)))]
pub fn workspace_effect_duration(deadline_ms: u64, now_epoch_ns: i128) -> Option<(u64, u32)> {
    let deadline_ns = i128::from(deadline_ms) * 1_000_000;
    let remaining = deadline_ns.checked_sub(now_epoch_ns)?;
    if remaining < 0 {
        return None;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::arithmetic::div_mod::lemma_fundamental_div_mod(remaining as int, 1_000_000_000);
        vstd::arithmetic::div_mod::lemma_mod_bound(remaining as int, 1_000_000_000);
    }
    let seconds = remaining / 1_000_000_000;
    if seconds > u64::MAX as i128 {
        return None;
    }
    Some((seconds as u64, (remaining % 1_000_000_000) as u32))
}

// Rule — A sampled time strictly after the recorded deadline is an expired budget. At or before the deadline, preserve the exact available duration or report the original range error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_budget_observation_result(deadline_ms, sampled_ns, remaining, invalid, result)))]
pub fn workspace_budget_observation<B, E>(
    deadline_ms: u64,
    sampled_ns: i128,
    remaining: Option<B>,
    invalid: E,
) -> Result<Option<B>, E> {
    if sampled_ns > i128::from(deadline_ms) * 1_000_000 {
        return Ok(None);
    }
    match remaining {
        Some(remaining) => Ok(Some(remaining)),
        None => Err(invalid),
    }
}
