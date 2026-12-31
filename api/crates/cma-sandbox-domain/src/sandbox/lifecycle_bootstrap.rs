//! Lifecycle startup admission and snapshot retry eligibility. No runtime effect is authorized here.

use super::agent_bootstrap::{
    agent_bootstrap_lineage, agent_bootstrap_operation, prepared_agent_bootstrap, BootstrapAgent,
    PreparedAgentState,
};
use super::{Sandbox, SandboxOrigin, Workspace};
use crate::agent::Agent;
use crate::sandbox::ProviderRequest;
use crate::workspace_bootstrap::{
    lifecycle_bootstrap_allows, workspace_bootstrap_lineage, workspace_preparation_deferred,
    BootstrapParent, BootstrapRuntime, LifecycleBootstrap,
};

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Early profile reservation must not turn ordinary parent preparation into
    /// a failed Workspace attempt while the Sandbox create operation publishes
    /// its bootstrap result.
    // formal: core — Route the retained parent and recovery fields. | workspace_bootstrap::workspace_preparation_deferred
    pub fn defers_lifecycle_workspace(&self, workspace: &Workspace) -> bool {
        workspace_preparation_deferred(
            self.workspace_bootstrap_parent(),
            workspace.workspace_bootstrap_child(),
            workspace.work.prepare_recovery.is_some(),
            self.runtime.is_some(),
        )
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

// formal: core — Compare the actual Workspace and Sandbox lineage. | workspace_bootstrap::workspace_bootstrap_lineage
pub fn bootstrap_workspace<Request: ProviderRequest>(
    sandbox: &Sandbox<Request>,
    workspace: &Workspace,
) -> bool {
    workspace_bootstrap_lineage(
        sandbox.workspace_bootstrap_parent(),
        workspace.workspace_bootstrap_child(),
    )
}

impl Agent {
    // formal: no decision — Borrow the retained identity, status, lease and stop request.
    fn lifecycle_bootstrap_agent(&self) -> BootstrapAgent<'_> {
        BootstrapAgent {
            owner: self.owner.as_str(),
            sandbox_id: self.sandbox_id.as_str(),
            workspace_id: self.workspace_id.as_str(),
            status: self.status,
            lease: self.operation_lease().map(|lease| {
                let retained = lease.observe();
                (retained.kind, retained.phase)
            }),
            stop_requested: self.requested_stop_reason.is_some(),
        }
    }

    // formal: core — Route the actual Agent and Sandbox bootstrap fields. | sandbox::agent_bootstrap::agent_bootstrap_operation
    pub fn lifecycle_bootstrap_operation<Request: ProviderRequest>(
        &self,
        parent: &Sandbox<Request>,
    ) -> Option<&str> {
        agent_bootstrap_operation(
            &self.origin,
            self.lifecycle_bootstrap_agent(),
            parent.workspace_bootstrap_parent(),
            self.runtime_effect_observation(),
        )
    }

    // formal: core — Route the actual Agent, Sandbox and Workspace lineage. | sandbox::agent_bootstrap::agent_bootstrap_lineage
    pub fn lifecycle_bootstrap_lineage<Request: ProviderRequest>(
        &self,
        parent: &Sandbox<Request>,
        workspace: &Workspace,
    ) -> Option<&str> {
        agent_bootstrap_lineage(
            &self.origin,
            self.lifecycle_bootstrap_agent(),
            parent.workspace_bootstrap_parent(),
            self.runtime_effect_observation(),
            workspace.id.as_str(),
            workspace.workspace_bootstrap_child(),
        )
    }

    // formal: core — Route the exact active parent and retained Agent retry state. | sandbox::agent_bootstrap::prepared_agent_bootstrap
    pub fn prepared_lifecycle_creation_lineage<Request: ProviderRequest>(
        &self,
        parent: &Sandbox<Request>,
        workspace: &Workspace,
    ) -> Option<&str> {
        prepared_agent_bootstrap(
            &self.origin,
            self.lifecycle_bootstrap_agent(),
            parent.workspace_bootstrap_parent(),
            PreparedAgentState {
                ready: self.ready_at.is_some(),
                failed: self.failure.is_some(),
                stopped: self.stopped_at.is_some(),
                deleted: self.deleted_at.is_some(),
                active_turn: self.conversation.active_turn.is_some(),
                operation: self.conversation.operation.is_some(),
                warm_conversation: self.work.warm_conversation_id.is_some(),
            },
            workspace.id.as_str(),
            workspace.workspace_bootstrap_child(),
        )
    }
}
