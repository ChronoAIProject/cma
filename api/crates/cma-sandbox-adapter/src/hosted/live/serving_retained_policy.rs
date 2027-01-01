use super::HostedAdapter;
use crate::hosted::live::retained_startup_policy::require;
use crate::{Result, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest};

#[async_trait::async_trait]
impl crate::RetainedStartupPolicyControl<crate::ConcreteSandboxAdapterTypes> for HostedAdapter {
    // formal: no decision — Delegate the original retained runtime request to its exact inspection driver.
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<crate::RetainedStartupPolicyPredecessor> {
        self.inspect_retained_exact(request).await
    }

    // formal: no decision — Forward the original request, successor and admitted policy upgrade.
    async fn upgrade_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<RuntimeHandle> {
        self.upgrade_retained_exact(request, next, admission).await
    }

    // formal: no decision — Forward the exact retained request and original admitted parking operation.
    async fn park_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        self.park_retained_exact(request, admission).await
    }

    // formal: blocked — Require the retained policy capability before forwarding the original readback. | Typed provider capability and async policy check | Use the selected original backend and keep its exact refusal or observed policy. | hosted::live::adapter::retained_policy::tests::missing_provider_policy_refuses_actual_hosted_readback
    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> Result<crate::RuntimeStartupPolicyObservation> {
        require(self.backend.as_ref())?
            .verify_retained_startup_policy(handle, readback)
            .await
    }
}

#[cfg(test)]
mod tests {
    use crate::codex::{CodexAdapter, CodexSandboxSpec};
    use crate::{AdapterError, RetainedStartupPolicyControl, RetainedStartupPolicyExpectation, RetainedStartupPolicyReadback, RuntimeHandle, RuntimeStatusRequest};

    #[tokio::test]
    async fn missing_provider_policy_refuses_actual_hosted_readback() {
        let (adapter, _backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let runtime = RuntimeStatusRequest {
            sandbox_id: "sandbox".into(), generation: 1, home_identity: "h".repeat(43),
        };
        let readback = RetainedStartupPolicyReadback {
            runtime: &runtime, boot_id: "boot", image: "fixture@sha256:image",
            config_digest: "sha256:config", expectation: RetainedStartupPolicyExpectation::Contract4,
        };
        assert!(matches!(
            adapter.hosted().verify_retained_startup_policy(&RuntimeHandle("runtime".into()), &readback).await,
            Err(AdapterError::Unsupported(message)) if message == "retained runtime startup policy is unavailable"
        ));
    }
}
