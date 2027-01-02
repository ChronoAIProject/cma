//! Lifecycle startup admission and snapshot retry eligibility. No runtime effect is authorized here.
use cma_sandbox_domain::workspace_bootstrap::{lifecycle_bootstrap_allows, LifecycleBootstrap};

use super::lifecycle::{MajorOpKind, OpExecPhase};
use super::{
    Agent, AgentOrigin, AgentStatus, Sandbox, SandboxOrigin, SandboxStatus, Workspace,
    WorkspaceStatus,
};
use cma_sandbox_domain::agent_transition::{no_agent_runtime_effects, AgentRuntimeEffects};

impl Sandbox {
    /// Early profile reservation must not turn ordinary parent preparation into
    /// a failed Workspace attempt while the Sandbox create operation publishes
    /// its bootstrap result.
    // formal: blocked — Observe the retained Lifecycle lease and exact child through lifecycle_workspace_deferral. | Legacy Sandbox and Workspace snapshots | Only an admitted preparing profile child without recovery can defer while credential or runtime is absent. | sandbox::lifecycle_bootstrap::tests::workspace_deferral_requires_original_bootstrap_child
    pub fn defers_lifecycle_workspace(&self, workspace: &Workspace) -> bool {
        let lifecycle = matches!(&self.origin, SandboxOrigin::Lifecycle { operation_id }
            if self.accepts_lifecycle_bootstrap(operation_id));
        cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::lifecycle_workspace_deferral(
            lifecycle,
            bootstrap_workspace(self, workspace),
            workspace.status,
            workspace.work.prepare_recovery.is_some(),
            self.credential.delivered,
            self.runtime.is_some(),
        )
    }

    // formal: blocked — Check the original operation and retained Create lease. | cross-crate call | Sandbox Domain proves lifecycle_bootstrap_allows. This function passes the status, the Sandbox ID and the retained lease. | sandbox::lifecycle_bootstrap::tests::profile_bootstrap_requires_the_exact_executing_create
    pub fn accepts_lifecycle_bootstrap(&self, operation_id: &str) -> bool {
        lifecycle_bootstrap_allows(
            self.status,
            self.id.as_str().as_bytes(),
            operation_id,
            self.lifecycle_bootstrap_observation(),
        )
    }

    // formal: no decision — Borrow the Lifecycle origin and its stored lease and state.
    pub fn lifecycle_bootstrap_observation(&self) -> Option<LifecycleBootstrap<'_>> {
        let SandboxOrigin::Lifecycle { operation_id } = &self.origin else {
            return None;
        };
        Some(LifecycleBootstrap {
            origin_operation: operation_id,
            lease: self.operation_lease().map(|lease| {
                let observed = lease.observe();
                (observed.kind, observed.phase, observed.id.as_bytes())
            }),
            has_suspension: self.lifecycle.suspended_runtime.is_some(),
            retired: self.retired_at.is_some(),
            failed: self.failure.is_some(),
        })
    }
}

/// The exact profile child is reserved once; its normal worker still prepares it later.
// formal: blocked — Qualify the actual owner, Sandbox, stored profile slot and child state through lifecycle_workspace_child. | Legacy aggregate and profile lookup | Manual or foreign children and terminal evidence refuse. | sandbox::lifecycle_bootstrap::tests::workspace_deferral_requires_original_bootstrap_child
pub(super) fn bootstrap_workspace(sandbox: &Sandbox, workspace: &Workspace) -> bool {
    use cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::{
        lifecycle_workspace_child, LifecycleWorkspaceChild,
    };
    lifecycle_workspace_child(LifecycleWorkspaceChild {
        parent_owner: sandbox.owner.as_str(),
        child_owner: workspace.owner.as_str(),
        parent_id: sandbox.id.as_str(),
        child_parent: workspace.sandbox_id.as_str(),
        profile_slot: workspace.bootstrap_profile_slot(),
        profile_matches: workspace.origin_matches_sandbox_profile(sandbox),
        status: workspace.status,
        failed: workspace.failed.is_some(),
        removed: workspace.removed_at.is_some(),
    })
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
    // formal: blocked — Pass the kind of the origin and the presence of each retained field. | cross-crate call | Sandbox Domain proves no_agent_runtime_effects. The rule needs a lifecycle origin and refuses any retained field. | sandbox::agent_service_tests::lifecycle::admission_permits_only_the_initial_preference_produced_for_this_title_and_origin
    pub fn has_no_runtime_effects(&self) -> bool {
        no_agent_runtime_effects(
            matches!(self.origin, AgentOrigin::Lifecycle { .. }),
            AgentRuntimeEffects {
                work_receipts: !self.work.receipts.is_empty(),
                cleanup_debt: !self.work.cleanup_debt.is_empty(),
                resolved_skills: self.work.resolved_skills.is_some(),
                warm_conversation_id: self.work.warm_conversation_id.is_some(),
                live_skills: !self.work.live_skills.is_empty(),
                conversation_id: self.conversation.conversation_id.is_some(),
                runtime_generation: self.conversation.runtime_generation.is_some(),
                active_turn: self.conversation.active_turn.is_some(),
                operation: self.conversation.operation.is_some(),
                queued_messages: !self.conversation.queued_messages.is_empty(),
                ready_at: self.ready_at.is_some(),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle::ActiveOpLease;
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

    #[test]
    fn workspace_deferral_requires_original_bootstrap_child() {
        use crate::profiles::WorkspaceProfileRef;
        use crate::sandbox::{TypedFailure, WorkspaceOrigin, WorkspacePrepareRecovery};
        let mut parent = sandbox();
        parent.status = SandboxStatus::Provisioning;
        parent.origin = SandboxOrigin::Lifecycle {
            operation_id: "original-launch".into(),
        };
        parent.hydrate_operation_lease(ActiveOpLease::successor(
            None,
            format!("create:{}", parent.id),
            MajorOpKind::ProvisionSandbox,
            "member".into(),
            0,
        ));
        let mut child = crate::sandbox::tests::workspace();
        child.owner = parent.owner.clone();
        child.sandbox_id = parent.id.clone();
        child.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
        child.status = WorkspaceStatus::Preparing;
        child.failed = None;
        child.removed_at = None;
        child.work.prepare_recovery = None;
        parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
            child.profile.id.clone(),
            child.profile.revision,
        )];
        let runtime = parent.runtime.take();
        assert!(runtime.is_some());
        parent.credential.delivered = false;
        assert!(bootstrap_workspace(&parent, &child));
        assert!(parent.defers_lifecycle_workspace(&child));
        let mut other = child.clone();
        other.owner = crate::SubjectId::new("foreign");
        assert!(!parent.defers_lifecycle_workspace(&other));
        other = child.clone();
        other.sandbox_id = crate::SandboxId("sbx_other".into());
        assert!(!parent.defers_lifecycle_workspace(&other));
        other = child.clone();
        other.origin = WorkspaceOrigin::Manual;
        assert!(!parent.defers_lifecycle_workspace(&other));
        other.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
        assert!(!parent.defers_lifecycle_workspace(&other));
        other = child.clone();
        other.profile.revision += 1;
        assert!(!parent.defers_lifecycle_workspace(&other));
        other = child.clone();
        other.status = WorkspaceStatus::Ready;
        assert!(bootstrap_workspace(&parent, &other));
        assert!(!parent.defers_lifecycle_workspace(&other));
        other.status = WorkspaceStatus::Removing;
        assert!(!bootstrap_workspace(&parent, &other));
        other = child.clone();
        other.failed = Some(TypedFailure {
            class: "fixture".into(),
            detail: "fixture".into(),
        });
        assert!(!parent.defers_lifecycle_workspace(&other));
        other = child.clone();
        other.removed_at = Some("2026-09-05T00:00:00Z".into());
        assert!(!parent.defers_lifecycle_workspace(&other));
        other = child.clone();
        other.work.prepare_recovery = Some(Box::new(WorkspacePrepareRecovery {
            binding_sha256: "a".repeat(64),
            original: layer3_adapter::WorkspaceRequest::new(
                "prepare",
                child.id.as_str().to_owned(),
                child.name.clone(),
                layer3_adapter::WorkspaceSource::Init,
            ),
            attempts: vec![],
        }));
        assert!(bootstrap_workspace(&parent, &other));
        assert!(!parent.defers_lifecycle_workspace(&other));
        let mut manual = parent.clone();
        manual.origin = SandboxOrigin::Manual;
        assert!(!manual.defers_lifecycle_workspace(&child));
        parent.credential.delivered = true;
        assert!(parent.defers_lifecycle_workspace(&child));
        parent.runtime = runtime;
        assert!(!parent.defers_lifecycle_workspace(&child));
        parent.credential.delivered = false;
        assert!(parent.defers_lifecycle_workspace(&child));
    }
}
