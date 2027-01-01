//! Decide which provider permit a retained Pause or Revive may reserve or replay.

use super::rules::PermitAction;
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("transition_permit_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermitPurpose {
    Forward,
    ReviveRollback,
}

/// The runtime record that the permit must name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermitRuntime {
    Current,
    Suspended,
}

/// The generation that the permit must carry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermitGeneration {
    Source,
    Operation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedPermitRoute {
    pub status: SandboxStatus,
    pub source: PermitRuntime,
    pub action: PermitAction,
    pub effect: &'static str,
    pub field: &'static str,
    pub generation: PermitGeneration,
}

/// Rule — Pause suspends the current runtime and Revive resumes the suspended one. Only the rollback of the newest Revive generation suspends it again.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retained_permit_route_rule(purpose, kind, phase, generation, high_water, route)))]
pub fn retained_permit_route(
    purpose: PermitPurpose,
    kind: MajorOpKind,
    phase: OpExecPhase,
    generation: u64,
    high_water: u64,
) -> Option<RetainedPermitRoute> {
    match (purpose, kind) {
        (PermitPurpose::Forward, MajorOpKind::PauseSandbox) => Some(RetainedPermitRoute {
            status: SandboxStatus::Pausing,
            source: PermitRuntime::Current,
            action: PermitAction::Suspend,
            effect: "pause.suspend",
            field: "op_runtime_transition_permit",
            generation: PermitGeneration::Source,
        }),
        (PermitPurpose::Forward, MajorOpKind::ReviveSandbox) => Some(RetainedPermitRoute {
            status: SandboxStatus::Reviving,
            source: PermitRuntime::Suspended,
            action: PermitAction::Resume,
            effect: "revive.resume",
            field: "op_runtime_transition_permit",
            generation: PermitGeneration::Source,
        }),
        (PermitPurpose::ReviveRollback, MajorOpKind::ReviveSandbox)
            if matches!(phase, OpExecPhase::FencingRollback) && generation == high_water =>
        {
            Some(RetainedPermitRoute {
                status: SandboxStatus::Reviving,
                source: PermitRuntime::Suspended,
                action: PermitAction::Suspend,
                effect: "revive.rollback_suspend",
                field: "op_revive_rollback_suspend_permit",
                generation: PermitGeneration::Operation,
            })
        }
        _ => None,
    }
}

/// Rule — Only the operation of this Sandbox may ask. A fenced operation can read its forward permit and cannot propose one.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_permit_request_rule(resource, claimed, observed, purpose, proposed, phase, allowed)))]
pub fn retained_permit_request<T>(
    resource: &OperationResource,
    claimed: &str,
    observed: &str,
    purpose: PermitPurpose,
    proposed: Option<&T>,
    phase: OpExecPhase,
) -> bool {
    if !matches!(resource, OperationResource::Sandbox) || claimed != observed {
        return false;
    }
    match (purpose, phase) {
        (PermitPurpose::Forward, OpExecPhase::FencingRollback) => proposed.is_none(),
        _ => true,
    }
}

// Rule — Return the exact permit route only for a request that the current Sandbox operation allows.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures qualified_permit_route_rule(resource, claimed, observed, purpose, proposed, kind, phase, generations, route)
))]
pub fn qualified_permit_route<T>(
    resource: &OperationResource,
    claimed: &str,
    observed: &str,
    purpose: PermitPurpose,
    proposed: Option<&T>,
    kind: MajorOpKind,
    phase: OpExecPhase,
    generations: (u64, u64),
) -> Option<RetainedPermitRoute> {
    let route = retained_permit_route(purpose, kind, phase, generations.0, generations.1)?;
    if retained_permit_request(resource, claimed, observed, purpose, proposed, phase) {
        Some(route)
    } else {
        None
    }
}

/// Rule — Only an executing operation can still dispatch. Its reads need an open deadline and no reserved rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures dispatch_open_rule(phase, open)))]
pub fn dispatch_open(phase: OpExecPhase) -> bool {
    matches!(phase, OpExecPhase::Executing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredPermitUse {
    Replay,
    Reserve,
    Replace,
}

/// Rule — The first proposal is reserved. A stored forward permit never changes, and only a rollback can replace its own permit with a different one.
#[cfg_attr(verus_keep_ghost, verus_spec(choice =>
    requires (stored, proposed) matches (Some(current), Some(next))
        ==> (purpose is ReviveRollback ==> (same.requires((current, next))
            && retained_comparison_single_answer(same, (current, next)))),
    ensures stored_permit_use_rule(purpose, stored, proposed, same, choice)
))]
pub fn stored_permit_use<T>(
    purpose: PermitPurpose,
    stored: Option<T>,
    proposed: Option<T>,
    same: impl FnOnce(T, T) -> bool,
) -> StoredPermitUse {
    match (stored, purpose, proposed) {
        (_, _, None) => StoredPermitUse::Replay,
        (None, _, Some(_)) => StoredPermitUse::Reserve,
        (Some(current), PermitPurpose::ReviveRollback, Some(next)) => {
            if same(current, next) {
                StoredPermitUse::Replay
            } else {
                StoredPermitUse::Replace
            }
        }
        (Some(_), PermitPurpose::Forward, Some(_)) => StoredPermitUse::Replay,
    }
}
