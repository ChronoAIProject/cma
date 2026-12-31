//! Lifecycle startup admission and snapshot retry eligibility. No runtime effect is authorized here.

use super::{Sandbox, SandboxOrigin, Workspace, WorkspaceOrigin, WorkspaceStatus};
use crate::sandbox::ProviderRequest;
use crate::workspace_bootstrap::{
    lifecycle_bootstrap_allows, BootstrapParent, BootstrapRuntime, LifecycleBootstrap,
};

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

    // formal: core — Check the original operation and retained Create lease. | workspace_bootstrap::lifecycle_bootstrap_allows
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

    // formal: no decision — Borrow the stored Sandbox bootstrap fields.
    pub fn workspace_bootstrap_parent(&self) -> BootstrapParent<'_> {
        BootstrapParent {
            sandbox_id: self.id.as_str(),
            owner: self.owner.as_str(),
            status: self.status,
            lifecycle: self.lifecycle_bootstrap_observation(),
            profiles: &self.profile.content.workspace_profiles,
            credential_delivered: self.credential.delivered,
        }
    }

    // formal: no decision — Project the recorded receiver generation, boot and Home presence.
    pub fn workspace_bootstrap_runtime(&self) -> BootstrapRuntime<'_> {
        BootstrapRuntime {
            high_water: self.lifecycle.runtime_generation_high_water,
            binding: self
                .runtime
                .as_ref()
                .map(|binding| (binding.provision_generation, binding.boot_id.as_deref())),
            home: self
                .lifecycle
                .home
                .as_ref()
                .map(|home| (home.receipt.is_some(), home.released)),
        }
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
