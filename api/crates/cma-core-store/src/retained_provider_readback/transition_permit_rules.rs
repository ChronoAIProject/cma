//! Decide which provider permit a retained Pause or Revive may reserve or replay.

use super::rules::PermitAction;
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
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retained_permit_route_rule(purpose, kind, phase, newest_generation, route)))]
pub fn retained_permit_route(
    purpose: PermitPurpose,
    kind: MajorOpKind,
    phase: OpExecPhase,
    newest_generation: bool,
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
            if matches!(phase, OpExecPhase::FencingRollback) && newest_generation =>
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
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_permit_request_rule(sandbox_operation, same_sandbox, purpose, proposes, phase, allowed)))]
pub fn retained_permit_request(
    sandbox_operation: bool,
    same_sandbox: bool,
    purpose: PermitPurpose,
    proposes: bool,
    phase: OpExecPhase,
) -> bool {
    if !sandbox_operation || !same_sandbox {
        return false;
    }
    match (purpose, phase) {
        (PermitPurpose::Forward, OpExecPhase::FencingRollback) => !proposes,
        _ => true,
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
#[cfg_attr(verus_keep_ghost, verus_spec(choice => ensures stored_permit_use_rule(purpose, stored, proposed_is_stored, choice)))]
pub fn stored_permit_use(
    purpose: PermitPurpose,
    stored: bool,
    proposed_is_stored: Option<bool>,
) -> StoredPermitUse {
    match (stored, purpose, proposed_is_stored) {
        (_, _, None) => StoredPermitUse::Replay,
        (false, _, Some(_)) => StoredPermitUse::Reserve,
        (true, PermitPurpose::ReviveRollback, Some(false)) => StoredPermitUse::Replace,
        (true, _, Some(_)) => StoredPermitUse::Replay,
    }
}
