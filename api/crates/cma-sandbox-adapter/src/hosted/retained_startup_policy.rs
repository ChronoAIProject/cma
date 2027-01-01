//! Implementation bound to the original Layer 3 caller types.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_retained_startup_policy_binding {
    () => {
use crate::{provider::ProviderSandboxRequest, Result, RuntimeHandle};

/// Provider operations for the admitted retained-home transition.
#[async_trait::async_trait]
pub trait HostedRetainedStartupPolicy: Send + Sync {
    async fn inspect_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<crate::RetainedStartupPolicyPredecessor>;

    async fn upgrade_retained_policy_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()>;

    // formal: no decision — Return the original unconditional unsupported default park response.
    async fn park_retained_policy_with_home(
        &self,
        _handle: &RuntimeHandle,
        _previous: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
        _admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "park retained runtime startup policy".into(),
        ))
    }

    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> Result<crate::RuntimeStartupPolicyObservation>;
}

// formal: core — Require the exact capability from the selected provider. | hosted::retained_deployment_policy::retained_policy_capability
pub(super) fn require(
    backend: &dyn super::HostedBackend,
) -> Result<&dyn HostedRetainedStartupPolicy> {
    cma_sandbox_adapter::retained_deployment_policy::retained_policy_capability(backend.retained_startup_policy()).map_err(|_| {
        crate::AdapterError::Unsupported("retained runtime startup policy is unavailable".into())
    })
}
    };
}
