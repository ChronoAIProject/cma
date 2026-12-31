use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reopen_rules_spec.rs");

/// Select the supervisor action for the recorded Sandbox operation leg.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_action_rule(kind, phase, fences, result)))]
pub fn reopen_action(
    kind: MajorOpKind,
    phase: OpExecPhase,
    fences: Option<(u64, u64)>,
) -> Option<&'static str> {
    if let Some((lease, observed)) = fences {
        if observed != lease {
            return None;
        }
    }
    match (kind, phase) {
        (MajorOpKind::ReviveSandbox, OpExecPhase::Executing) => Some("revive.restore_reopen_batch"),
        (MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing) => {
            Some("update.target.restore_reopen_batch")
        }
        (MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback) => {
            Some("update.rollback.restore_reopen_batch")
        }
        _ => None,
    }
}

/// A native reopen can restore choices only for the exact receipt of an idle, unapplied Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_reopen_choice_rule(expected, runtime_operation, fence, application_revision, active_turn, result)))]
pub fn native_reopen_choices(
    expected: Option<(u64, &str)>,
    runtime_operation: &str,
    fence: u64,
    application_revision: Option<u64>,
    active_turn: Option<u64>,
) -> bool {
    match expected {
        Some((lease_fence, operation_key)) => {
            lease_fence == fence
                && operation_key == runtime_operation
                && application_revision.is_none()
                && active_turn.is_none()
        }
        None => false,
    }
}
