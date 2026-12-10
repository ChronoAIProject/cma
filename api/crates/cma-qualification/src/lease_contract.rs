//! The candidate's active operation lease vocabulary and execution budgets.
//!
//! Qualification compares its frozen hard caps and receipt phase names with
//! these values, so a changed lifecycle contract fails the qualification build
//! instead of silently measuring an outdated limit.

use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use std::time::Duration;

/// Every admitted major operation, in the order the lease contract declares them.
pub const MAJOR_OPERATIONS: [MajorOpKind; 13] = [
    MajorOpKind::ClaimPreparedSandbox,
    MajorOpKind::ProvisionSandbox,
    MajorOpKind::CreateWorkspace,
    MajorOpKind::RemoveWorkspace,
    MajorOpKind::StartAgent,
    MajorOpKind::Turn,
    MajorOpKind::StopAgent,
    MajorOpKind::RestartAgent,
    MajorOpKind::DeleteAgent,
    MajorOpKind::PauseSandbox,
    MajorOpKind::ReviveSandbox,
    MajorOpKind::UpdateSandboxImage,
    MajorOpKind::RetireSandbox,
];

/// The persisted lease renewal interval.
pub const LEASE_DURATION: Duration = ActiveOpLease::LEASE_DURATION;

/// A major operation's persisted name and its admitted execution budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationBudget {
    pub kind: &'static str,
    pub hard_deadline: Duration,
}

/// The persisted name of a major operation.
pub const fn operation_name(kind: MajorOpKind) -> &'static str {
    // Exhaustive without a wildcard: a new operation must be qualified here.
    match kind {
        MajorOpKind::ClaimPreparedSandbox => "claim_prepared_sandbox",
        MajorOpKind::ProvisionSandbox => "provision_sandbox",
        MajorOpKind::CreateWorkspace => "create_workspace",
        MajorOpKind::RemoveWorkspace => "remove_workspace",
        MajorOpKind::StartAgent => "start_agent",
        MajorOpKind::Turn => "turn",
        MajorOpKind::StopAgent => "stop_agent",
        MajorOpKind::RestartAgent => "restart_agent",
        MajorOpKind::DeleteAgent => "delete_agent",
        MajorOpKind::PauseSandbox => "pause_sandbox",
        MajorOpKind::ReviveSandbox => "revive_sandbox",
        MajorOpKind::UpdateSandboxImage => "update_sandbox_image",
        MajorOpKind::RetireSandbox => "retire_sandbox",
    }
}

/// The persisted name of an execution phase.
pub const fn phase_name(phase: OpExecPhase) -> &'static str {
    match phase {
        OpExecPhase::Executing => "executing",
        OpExecPhase::FencingRollback => "fencing_rollback",
    }
}

/// The persisted phase of a lease that is fencing physical effects before rollback.
pub const FENCING_ROLLBACK_PHASE: &str = phase_name(OpExecPhase::FencingRollback);

/// The persisted phase of a lease that is executing its operation.
pub const EXECUTING_PHASE: &str = phase_name(OpExecPhase::Executing);

/// The budget of the named operation, if the candidate admits it.
pub fn budget(kind: &str) -> Option<OperationBudget> {
    MAJOR_OPERATIONS
        .into_iter()
        .find(|operation| operation_name(*operation) == kind)
        .map(|operation| OperationBudget {
            kind: operation_name(operation),
            hard_deadline: operation.hard_deadline(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_the_persisted_lease_encoding() {
        for operation in MAJOR_OPERATIONS {
            assert_eq!(
                serde_json::to_value(operation).unwrap(),
                serde_json::Value::from(operation_name(operation))
            );
            assert_eq!(
                budget(operation_name(operation)).unwrap().hard_deadline,
                operation.hard_deadline()
            );
        }
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            assert_eq!(
                serde_json::to_value(phase).unwrap(),
                serde_json::Value::from(phase_name(phase))
            );
        }
        let names: std::collections::BTreeSet<_> =
            MAJOR_OPERATIONS.into_iter().map(operation_name).collect();
        assert_eq!(names.len(), MAJOR_OPERATIONS.len());
        assert_eq!(budget("legacy_rotate_credentials"), None);
    }
}
