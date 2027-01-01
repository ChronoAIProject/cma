//! Implementation bound to the original Layer 3 caller types.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_retained_policy_native {
    () => {
use super::AgentSandboxBackend;
use crate::{provider::ProviderSandboxRequest, Result, RuntimeHandle};

#[async_trait::async_trait]
impl crate::hosted::live::HostedRetainedStartupPolicy for AgentSandboxBackend {
    // formal: no decision — Forward the original runtime, request and Home to the native observation port.
    async fn inspect_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyPredecessor> {
        self.client
            .observe_retained_startup_policy_predecessor(handle, request, home)
            .await
    }

    // formal: blocked — Upgrade the original retained provider, apply its actual optional deadline and bind the original admitted target. | Native provider upgrade, deadline and assignment effects | Keep the original successful upgrade and funded observation before binding. | startup_breaker_fresh_resume_revive_and_upgrade_deliver_without_delay
    async fn upgrade_retained_policy_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        admission: &cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        self.client
            .upgrade_retained_startup_policy(handle, previous, home, admission)
            .await?;
        if let Some(until) = next.funded_until {
            self.client
                .set_runtime_deadline(handle, next, until)
                .await?;
        }
        let target = crate::agent_sandbox::native::TargetStartupExpectation {
            sandbox_uid: admission.predecessor.uid.clone(),
            generation: admission.successor_generation,
            target_image: admission.target_image.to_owned(),
        };
        self.bind_resumed(handle, next, super::binding::Readiness::Upgrade(&target))
            .await
    }

    // formal: no decision — Forward the original runtime, predecessor, Home and admission to the native park port.
    async fn park_retained_policy_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        admission: &cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        self.client
            .park_retained_startup_policy(handle, previous, home, admission)
            .await
    }

    // formal: no decision — Forward the original runtime and readback to the native observation port.
    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &cma_sandbox_contract::runtime_startup_policy::RetainedStartupPolicyReadback<'_, cma_runtime_wire::runtime_status::RuntimeStatusRequest>,
    ) -> Result<cma_runtime_wire::runtime_startup_policy::RuntimeStartupPolicyObservation> {
        self.transport
            .verify_retained_startup_policy(handle, readback)
            .await
    }
}
    };
}
