//! Lifecycle startup admission and snapshot retry eligibility. No runtime effect is authorized here.
use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::{
    Agent, AgentOrigin, AgentStatus, Sandbox, SandboxOrigin, SandboxStatus, Workspace,
    WorkspaceOrigin, WorkspaceStatus,
};

impl Sandbox {
    /// The cold parent's terminal transaction still owns its reserved Workspace during rollback.
    pub fn defers_lifecycle_workspace(&self, workspace: &Workspace) -> bool {
        let Some(lease) = self.lifecycle_create_lease() else {
            return false;
        };
        bootstrap_workspace(self, workspace)
            && workspace.status == WorkspaceStatus::Preparing
            && workspace.work.prepare_recovery.is_none()
            && match lease.phase {
                OpExecPhase::Executing => !self.credential.delivered || self.runtime.is_none(),
                OpExecPhase::FencingRollback => {
                    lease.op_kind == MajorOpKind::ProvisionSandbox
                        && matches!(
                            workspace.origin,
                            WorkspaceOrigin::SandboxProfile { index: 0 }
                        )
                        && workspace.is_unclaimed_initial_prepare()
                }
            }
    }

    pub fn accepts_lifecycle_bootstrap(&self, operation_id: &str) -> bool {
        matches!(&self.origin, SandboxOrigin::Lifecycle { operation_id: original } if original == operation_id)
            && self
                .lifecycle_create_lease()
                .is_some_and(|lease| lease.phase == OpExecPhase::Executing)
    }

    fn lifecycle_create_lease(&self) -> Option<&ActiveOpLease> {
        let lease = self.operation_lease()?;
        (matches!(self.origin, SandboxOrigin::Lifecycle { .. })
            && self.status == SandboxStatus::Provisioning
            && matches!(
                lease.op_kind,
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
            )
            && lease.op_id == format!("create:{}", self.id)
            && self.lifecycle.suspended_runtime.is_none()
            && self.retired_at.is_none()
            && self.failure.is_none())
        .then_some(lease)
    }
}

/// The exact profile child is reserved once; its normal worker still prepares it later.
pub(super) fn bootstrap_workspace(sandbox: &Sandbox, workspace: &Workspace) -> bool {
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

impl Agent {
    /// Match the admitted lifecycle operation before allowing early Agent creation.
    pub fn bootstrap_operation<'a>(&'a self, parent: &Sandbox) -> Option<&'a str> {
        let AgentOrigin::Lifecycle { operation_id } = &self.origin else {
            return None;
        };
        (self.owner == parent.owner
            && self.sandbox_id == parent.id
            && self.status == AgentStatus::Starting
            && self.operation_lease().is_none_or(|lease| {
                lease.op_kind == MajorOpKind::StartAgent && lease.phase == OpExecPhase::Executing
            })
            && self.requested_stop_reason.is_none()
            && self.has_no_runtime_effects()
            && parent.accepts_lifecycle_bootstrap(operation_id))
        .then_some(operation_id)
    }

    pub fn bootstrap_lineage<'a>(
        &'a self,
        parent: &Sandbox,
        workspace: &Workspace,
    ) -> Option<&'a str> {
        self.bootstrap_operation(parent)
            .filter(|_| self.workspace_id == workspace.id && bootstrap_workspace(parent, workspace))
    }

    /// A retained prepared conversation can finish startup after its parent is
    /// Active. This identifies only retry eligibility after an uncommitted
    /// command conflict; every attempt must still reauthorize and reserve.
    pub(in crate::sandbox) fn prepared_creation_lineage<'a>(
        &'a self,
        parent: &Sandbox,
        workspace: &Workspace,
    ) -> Option<&'a str> {
        let AgentOrigin::Lifecycle { operation_id } = &self.origin else {
            return None;
        };
        (matches!(&parent.origin, SandboxOrigin::Lifecycle { operation_id: original }
            if original == operation_id)
            && self.owner == parent.owner
            && self.sandbox_id == parent.id
            && self.workspace_id == workspace.id
            && bootstrap_workspace(parent, workspace)
            && workspace.status == WorkspaceStatus::Ready
            && parent.status == SandboxStatus::Active
            && parent.lifecycle.suspended_runtime.is_none()
            && parent.retired_at.is_none()
            && parent.failure.is_none()
            && self.status == AgentStatus::Starting
            && self.operation_lease().is_some_and(|lease| {
                lease.op_kind == MajorOpKind::StartAgent && lease.phase == OpExecPhase::Executing
            })
            && self.ready_at.is_none()
            && self.requested_stop_reason.is_none()
            && self.failure.is_none()
            && self.stopped_at.is_none()
            && self.deleted_at.is_none()
            && self.conversation.active_turn.is_none()
            && self.conversation.operation.is_none()
            && self.work.warm_conversation_id.is_some())
        .then_some(operation_id)
    }

    /// Every runtime mutation records debt before dispatch. Absence of both debt
    /// and receipts on this lifecycle reservation proves there is nothing to remove.
    pub fn has_no_runtime_effects(&self) -> bool {
        matches!(self.origin, AgentOrigin::Lifecycle { .. })
            && self.work.receipts.is_empty()
            && self.work.cleanup_debt.is_empty()
            && self.work.resolved_skills.is_none()
            && self.work.warm_conversation_id.is_none()
            && self.work.live_skills.is_empty()
            && self.conversation.conversation_id.is_none()
            && self.conversation.runtime_generation.is_none()
            && self.conversation.active_turn.is_none()
            && self.conversation.operation.is_none()
            && self.conversation.queued_messages.is_empty()
            && self.ready_at.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle_test_support::sandbox;
    use crate::sandbox::store::WorkspaceAdmissionKind;

    #[test]
    fn profile_bootstrap_requires_the_exact_executing_create() {
        let mut parent = sandbox();
        parent.origin = SandboxOrigin::Lifecycle {
            operation_id: "original-launch".into(),
        };
        parent.status = SandboxStatus::Provisioning;
        assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
        assert!(!WorkspaceAdmissionKind::SandboxProfile.accepts(&parent));

        let create_id = format!("create:{}", parent.id);
        for kind in [
            MajorOpKind::ProvisionSandbox,
            MajorOpKind::ClaimPreparedSandbox,
        ] {
            let lease = ActiveOpLease::successor(None, create_id.clone(), kind, "member".into(), 0)
                .unwrap();
            parent.hydrate_operation_lease(Some(lease));
            assert!(parent.accepts_lifecycle_bootstrap("original-launch"));
            assert!(WorkspaceAdmissionKind::SandboxProfile.accepts(&parent));
            assert!(!parent.accepts_lifecycle_bootstrap("another-launch"));
            assert!(!parent.accepts_lifecycle_bootstrap(&create_id));
        }
        let executing = parent.operation_lease().unwrap().clone();
        parent.status = SandboxStatus::Active;
        assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
        assert!(!WorkspaceAdmissionKind::SandboxProfile.accepts(&parent));
        parent.status = SandboxStatus::Provisioning;

        let mut unrelated = executing.clone();
        unrelated.op_id = "create:another-sandbox".into();
        parent.hydrate_operation_lease(Some(unrelated));
        assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
        let mut unrelated = executing.clone();
        unrelated.op_kind = MajorOpKind::ReviveSandbox;
        parent.hydrate_operation_lease(Some(unrelated));
        assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
        let mut rollback = executing.clone();
        rollback.phase = OpExecPhase::FencingRollback;
        parent.hydrate_operation_lease(Some(rollback));
        assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
        assert!(!WorkspaceAdmissionKind::SandboxProfile.accepts(&parent));

        parent.hydrate_operation_lease(Some(executing));
        parent.origin = SandboxOrigin::Manual;
        assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
    }
}
