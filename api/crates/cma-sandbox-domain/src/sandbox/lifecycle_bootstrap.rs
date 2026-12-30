//! Lifecycle startup admission and snapshot retry eligibility. No runtime effect is authorized here.

use super::{Sandbox, SandboxOrigin, SandboxStatus, Workspace, WorkspaceOrigin, WorkspaceStatus};
use crate::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::ProviderRequest;

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Early profile reservation must not turn ordinary parent preparation into
    /// a failed Workspace attempt while the Sandbox create operation publishes
    /// its bootstrap result.
    pub fn defers_lifecycle_workspace(&self, workspace: &Workspace) -> bool {
        matches!(&self.origin, SandboxOrigin::Lifecycle { operation_id }
            if self.accepts_lifecycle_bootstrap(operation_id))
            && bootstrap_workspace(self, workspace)
            && workspace.status == WorkspaceStatus::Preparing
            && workspace.work.prepare_recovery.is_none()
            && (!self.credential.delivered || self.runtime.is_none())
    }

    pub fn accepts_lifecycle_bootstrap(&self, operation_id: &str) -> bool {
        matches!(&self.origin, SandboxOrigin::Lifecycle { operation_id: original } if original == operation_id)
            && self.status == SandboxStatus::Provisioning
            && self.operation_lease().is_some_and(|lease| {
                matches!(
                    lease.op_kind,
                    MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
                ) && lease.phase == OpExecPhase::Executing
                    && lease.op_id == format!("create:{}", self.id)
            })
            && self.lifecycle.suspended_runtime.is_none()
            && self.retired_at.is_none()
            && self.failure.is_none()
    }
}

pub fn bootstrap_workspace<Request: ProviderRequest>(
    sandbox: &Sandbox<Request>,
    workspace: &Workspace,
) -> bool {
    workspace.owner == sandbox.owner
        && workspace.sandbox_id == sandbox.id
        && matches!(workspace.origin, WorkspaceOrigin::SandboxProfile { .. })
        && workspace.origin_matches_sandbox_profile(sandbox)
        && matches!(
            workspace.status,
            WorkspaceStatus::Preparing | WorkspaceStatus::Ready
        )
        && workspace.failed.is_none()
        && workspace.removed_at.is_none()
}
