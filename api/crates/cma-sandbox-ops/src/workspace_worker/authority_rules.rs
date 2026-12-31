use cma_sandbox_domain::lease::OpExecPhase;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::workspace_bootstrap::{
    workspace_bootstrap_allows, BootstrapParent, BootstrapRuntime, BootstrapUse, BootstrapWorkspace,
};

use crate::reconciliation_telemetry_rules::duration_parts;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_rules_spec.rs");

// Rule — CLAUDE.md §5, The database is the only authority. Only an executing claim with a representable Unix deadline can send a Workspace effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_effect_deadline_rule(phase, deadline_ms, result)))]
pub fn workspace_effect_deadline(phase: OpExecPhase, deadline_ms: i64) -> Option<u64> {
    if matches!(phase, OpExecPhase::Executing) && deadline_ms >= 0 {
        Some(deadline_ms as u64)
    } else {
        None
    }
}

// Rule — Refuse a deadline earlier than the clock sample and return every remaining nanosecond, including zero at equality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_remaining_budget_rule(deadline_ms, observed, result)))]
pub fn workspace_remaining_budget(
    deadline_ms: u64,
    observed: Result<u128, u128>,
) -> Option<(u64, u32)> {
    let deadline = deadline_ms as u128 * 1_000_000;
    let remaining = match observed {
        Ok(since_epoch) => deadline.checked_sub(since_epoch),
        Err(before_epoch) => deadline.checked_add(before_epoch),
    };
    match remaining {
        Some(nanos) => duration_parts(nanos),
        None => None,
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Use only the Workspace work fence recorded for the claimant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_claimed_fence_rule(lease, holder, result)))]
pub fn workspace_claimed_fence(lease: Option<(&str, u64)>, holder: &str) -> Option<u64> {
    match lease {
        Some((leased_to, fence)) if leased_to == holder => Some(fence),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceParent<'a> {
    pub bootstrap: BootstrapParent<'a>,
    pub capturing_checkpoint: bool,
    pub archive_verified: Option<bool>,
}

// Rule — CLAUDE.md §5, The database is the only authority. Qualify the exact parent with an active or admitted profile runtime before publishing Workspace effects.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_parent_rule(parent, child, runtime, result)))]
pub fn workspace_parent_allows(
    parent: WorkspaceParent<'_>,
    child: BootstrapWorkspace<'_>,
    runtime: BootstrapRuntime<'_>,
) -> bool {
    parent.bootstrap.sandbox_id == child.sandbox_id
        && parent.bootstrap.owner == child.owner
        && parent.bootstrap.credential_delivered
        && !parent.capturing_checkpoint
        && !matches!(parent.archive_verified, Some(false))
        && (matches!(parent.bootstrap.status, SandboxStatus::Active)
            || workspace_bootstrap_allows(parent.bootstrap, child, runtime, BootstrapUse::Prepare))
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Carry the current positive generation and the original nonempty boot to the runtime request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_runtime_rule(generation, high_water, boot, result)))]
pub fn workspace_runtime_identity(
    generation: Option<u64>,
    high_water: u64,
    boot: Option<&str>,
) -> Option<(u64, &str)> {
    match (generation, boot) {
        (Some(generation), Some(boot))
            if generation > 0 && generation == high_water && !boot.is_empty() =>
        {
            Some((generation, boot))
        }
        _ => None,
    }
}

/// The request and receipt recorded together on the parent Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceHome<Request, Receipt> {
    pub request: Request,
    pub receipt: Option<Receipt>,
    pub released: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceMutationPlan<'a, Request, Receipt> {
    Conflict,
    NotReady,
    Authorized {
        originating_fence: u64,
        sandbox_id: &'a str,
        generation: u64,
        boot_id: &'a str,
        request: Request,
        receipt: Receipt,
    },
}

// Rule — A Workspace mutation first requires parent custody. Then use only the current receiver and the unreleased Home request and receipt from that parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_mutation_plan_rule(
    parent, child, runtime, high_water, home, origin, result,
)))]
pub fn workspace_mutation_plan<'a, Request, Receipt>(
    parent: WorkspaceParent<'a>,
    child: BootstrapWorkspace<'_>,
    runtime: Option<(Option<u64>, Option<&'a str>)>,
    high_water: u64,
    home: Option<WorkspaceHome<Request, Receipt>>,
    origin: u64,
) -> WorkspaceMutationPlan<'a, Request, Receipt> {
    let sandbox_id = parent.bootstrap.sandbox_id;
    let storage = match &home {
        Some(home) => Some((home.receipt.is_some(), home.released)),
        None => None,
    };
    if !workspace_parent_allows(
        parent,
        child,
        BootstrapRuntime {
            high_water,
            binding: runtime,
            home: storage,
        },
    ) {
        return WorkspaceMutationPlan::Conflict;
    }
    let Some((recorded, boot)) = runtime else {
        return WorkspaceMutationPlan::NotReady;
    };
    let Some((generation, boot_id)) = workspace_runtime_identity(recorded, high_water, boot) else {
        return WorkspaceMutationPlan::NotReady;
    };
    match home {
        Some(WorkspaceHome {
            request,
            receipt: Some(receipt),
            released: false,
        }) => WorkspaceMutationPlan::Authorized {
            originating_fence: origin,
            sandbox_id,
            generation,
            boot_id,
            request,
            receipt,
        },
        _ => WorkspaceMutationPlan::NotReady,
    }
}
