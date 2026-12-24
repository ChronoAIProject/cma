//! Definitions that move to `cma-core-store`.

use super::*;

pub(super) fn reopen_action(kind: MajorOpKind, phase: OpExecPhase) -> Option<&'static str> {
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

pub(crate) fn belongs_to_sandbox_reopen(
    sandbox: &Sandbox,
    runtime_operation: &str,
    fence: u64,
) -> bool {
    sandbox
        .operation_lease()
        .filter(|lease| lease.op_fence == fence)
        .is_some_and(|lease| {
            reopen_action(lease.op_kind, lease.phase).is_some_and(|action| {
                lease
                    .effect_keys(sandbox.id.as_str())
                    .supervisor_operation_key(action)
                    .as_str()
                    == runtime_operation
            })
        })
}
